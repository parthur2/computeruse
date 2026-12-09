//! ONNX Runtime 引擎：加载 det/rec/cls 三个模型，提供检测与识别能力。
//! 运行时用 `load-dynamic` 动态加载随包分发的 onnxruntime.dll，不做编译期链接。

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use ort::session::Session;
use ort::value::Tensor;

use super::types::Block;

/// 一次识别（rec 模型）的结果：文本 + 置信度。
#[derive(Clone, Debug)]
pub struct Recognized {
    pub text: String,
    pub score: f32,
}

/// 三个模型的会话与字典；进程内单例（模型加载一次，之后复用）。
pub struct Engine {
    det: Mutex<Session>,
    rec: Mutex<Session>,
    cls: Mutex<Session>,
    /// 识别模型的 CTC 字典（来自模型 metadata 的 character 键）。
    characters: Vec<String>,
}

/// 引擎不可用时的原因（带错误码，便于模型对症）。
pub type EngineResult<T> = Result<T, String>;

/// 引擎单例槽位。
fn slot() -> &'static Mutex<Option<&'static Engine>> {
    static SLOT: OnceLock<Mutex<Option<&'static Engine>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// 定位 ONNX Runtime 的动态库：环境变量 → 交付目录 → 源码仓库布局。
pub fn runtime_dll() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("MEMOC_ORT_DLL") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let root = exe_dir()?;
    for candidate in [
        root.join("onnxruntime").join(runtime_dll_name()),
        root.join("..").join("onnxruntime").join(runtime_dll_name()),
        root.join(runtime_dll_name()),
    ] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// 运行时动态库名（Windows 是 onnxruntime.dll，Linux 是 libonnxruntime.so）。
pub fn runtime_dll_name() -> &'static str {
    if cfg!(windows) {
        "onnxruntime.dll"
    } else {
        "libonnxruntime.so"
    }
}

/// 定位模型目录（det/rec/cls 三个 .onnx 的所在目录）。
pub fn model_dir() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("MEMOC_ORT_MODELS") {
        let path = PathBuf::from(path);
        if path.is_dir() {
            return Some(path);
        }
    }
    let root = exe_dir()?;
    for candidate in [
        root.join("onnxruntime").join("models"),
        root.join("..").join("onnxruntime").join("models"),
    ] {
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

/// 当前可执行文件所在目录。
fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
}

/// 加载引擎（首次调用会真正读模型，约几百毫秒）；已加载则复用。
pub fn engine() -> EngineResult<&'static Engine> {
    let mut guard = slot()
        .lock()
        .map_err(|_| "[ocr_engine_busy] 引擎锁获取失败".to_owned())?;
    if let Some(engine) = *guard {
        return Ok(engine);
    }
    let created: &'static Engine = Box::leak(Box::new(load_engine()?));
    *guard = Some(created);
    Ok(created)
}

/// 打开三个模型会话并读取字典。
fn load_engine() -> EngineResult<Engine> {
    let dll = runtime_dll().ok_or_else(|| {
        format!(
            "[ocr_ort_missing] 找不到 ONNX Runtime 动态库（已查 MEMOC_ORT_DLL 与 <exeDir>/onnxruntime/{}）。\
             下一步：按 assets/onnxruntime/README.md 下载运行时，放到 <exeDir>/onnxruntime/。",
            runtime_dll_name()
        )
    })?;
    let dir = model_dir().ok_or_else(|| {
        "[ocr_models_missing] 找不到 OCR 模型目录（已查 MEMOC_ORT_MODELS 与 <exeDir>/onnxruntime/models/）。\
         下一步：按 assets/onnxruntime/README.md 下载三个模型，放到 <exeDir>/onnxruntime/models/。"
            .to_owned()
    })?;
    let environment = ort::init_from(&dll)
        .map_err(|error| format!("[ocr_ort_load] 加载 ONNX Runtime 失败：{error}"))?
        .with_name("memoc-ocr")
        .build()
        .map_err(|error| format!("[ocr_ort_load] 初始化 ONNX Runtime 失败：{error}"))?;
    let det = open_session(&environment, &dir.join("ch_PP-OCRv3_det_infer.onnx"))?;
    let rec = open_session(&environment, &dir.join("ch_PP-OCRv3_rec_infer.onnx"))?;
    let cls = open_session(&environment, &dir.join("ch_ppocr_mobile_v2.0_cls_infer.onnx"))?;
    let characters = read_characters(&rec)?;
    Ok(Engine {
        det: Mutex::new(det),
        rec: Mutex::new(rec),
        cls: Mutex::new(cls),
        characters,
    })
}

/// 打开一个模型会话。
fn open_session(environment: &ort::environment::Environment, path: &Path) -> EngineResult<Session> {
    if !path.is_file() {
        return Err(format!(
            "[ocr_models_missing] 模型文件不存在：{}",
            path.display()
        ));
    }
    ort::session::Session::builder(environment)
        .map_err(|error| format!("[ocr_ort_session] 会话构建器失败：{error}"))?
        .with_intra_threads(4)
        .map_err(|error| format!("[ocr_ort_session] 线程数设置失败：{error}"))?
        .commit_from_file(path)
        .map_err(|error| format!("[ocr_ort_session] 加载模型失败（{}）：{error}", path.display()))
}

/// 读取识别模型 metadata 里的 character 字典（6623 字，PP-OCRv3 内嵌）。
fn read_characters(session: &Session) -> EngineResult<Vec<String>> {
    let metadata = session
        .metadata()
        .map_err(|error| format!("[ocr_ort_session] 读模型元数据失败：{error}"))?;
    let raw = metadata.custom("character").ok_or_else(|| {
        "[ocr_models_invalid] 识别模型缺 character 字典（metadata 里没有该键）".to_owned()
    })?;
    let mut characters: Vec<String> = raw.lines().map(str::to_owned).collect();
    characters.push(" ".to_owned());
    characters.insert(0, "blank".to_owned());
    Ok(characters)
}

/// 取会话的可变借用（ONNX Runtime 的 Run 不是线程安全的）。
fn lock<'a>(mutex: &'a Mutex<Session>, tag: &str) -> EngineResult<MutexGuard<'a, Session>> {
    mutex
        .lock()
        .map_err(|_| format!("[ocr_ort_session] {tag} 会话锁获取失败"))
}

impl Engine {
    /// 字典（index → 字符），index 0 是 blank。
    pub fn characters(&self) -> &[String] {
        &self.characters
    }

    /// 跑检测模型，得到概率图（1 × 1 × H × W，行优先）。
    pub fn detect_prob(&self, input: Tensor<f32>) -> EngineResult<Vec<f32>> {
        let mut session = lock(&self.det, "检测")?;
        let outputs = session
            .run(ort::inputs!["x" => input])
            .map_err(|error| format!("[ocr_ort_infer] 检测推理失败：{error}"))?;
        let (_, data) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|error| format!("[ocr_ort_infer] 检测输出读取失败：{error}"))?;
        Ok(data.to_vec())
    }

    /// 跑识别模型，返回 CTC 原始输出（时间步数、字典大小、展平数据）。
    ///
    /// 参数：input 为 1×3×48×W 的输入张量；返回 (时间步, 字典大小, 数据)。
    pub fn recognize_raw(&self, input: Tensor<f32>) -> EngineResult<(usize, usize, Vec<f32>)> {
        let mut session = lock(&self.rec, "识别")?;
        let outputs = session
            .run(ort::inputs!["x" => input])
            .map_err(|error| format!("[ocr_ort_infer] 识别推理失败：{error}"))?;
        let (shape, data) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|error| format!("[ocr_ort_infer] 识别输出读取失败：{error}"))?;
        let steps = if shape.len() >= 2 { shape[1] as usize } else { 0 };
        let classes = if shape.len() >= 3 { shape[2] as usize } else { 0 };
        Ok((steps, classes, data.to_vec()))
    }

    /// 跑方向分类模型，返回每张图的类别下标与该类概率（0=正立，1=倒置）。
    ///
    /// 参数：input 为 N×3×48×192 的输入张量；返回与输入等长的类别结果。
    pub fn classify_angle(&self, input: Tensor<f32>) -> EngineResult<Vec<(usize, f32)>> {
        let mut session = lock(&self.cls, "方向")?;
        let outputs = session
            .run(ort::inputs!["x" => input])
            .map_err(|error| format!("[ocr_ort_infer] 方向分类失败：{error}"))?;
        let (shape, data) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|error| format!("[ocr_ort_infer] 方向输出读取失败：{error}"))?;
        let count = if shape.is_empty() { 0 } else { shape[0] as usize };
        let mut out = Vec::with_capacity(count);
        for index in 0..count {
            let base = index * 2;
            if base + 1 >= data.len() {
                out.push((0, 0.0));
                continue;
            }
            let mut best = 0usize;
            if data[base + 1] > data[base] {
                best = 1;
            }
            out.push((best, data[base + best]));
        }
        Ok(out)
    }
}

/// 对一段 CTC 概率做 argmax，得到类别下标与概率。
///
/// 参数：row 为一个时间步的各类别概率；返回 (类别下标, 概率)。
pub fn argmax(row: &[f32]) -> (usize, f32) {
    let mut best = 0usize;
    let mut best_value = f32::MIN;
    for (index, value) in row.iter().enumerate() {
        if *value > best_value {
            best_value = *value;
            best = index;
        }
    }
    (best, best_value)
}

/// 把 CTC 序列解码成文本（去重复、跳过 blank），置信度取有效字符的平均值。
///
/// 参数：indices 为逐时间步的类别下标；scores 为对应概率；characters 为字典。
pub fn decode_ctc(indices: &[usize], scores: &[f32], characters: &[String]) -> Recognized {
    let mut text = String::new();
    let mut collected: Vec<f32> = Vec::new();
    for (index, &label) in indices.iter().enumerate() {
        let repeated = index > 0 && indices[index - 1] == label;
        if label == 0 || repeated {
            continue;
        }
        if let Some(character) = characters.get(label) {
            text.push_str(character);
            collected.push(scores.get(index).copied().unwrap_or(0.0));
        }
    }
    let total: f64 = collected.iter().map(|value| *value as f64).sum();
    let score = (total + 1e-50) / (collected.len() as f64 + 1.0);
    Recognized {
        text,
        score: score as f32,
    }
}

/// 检测结果 → 文本块列表（过滤空文本）。
pub fn to_blocks(raw: Vec<Block>) -> Vec<Block> {
    raw.into_iter().filter(|block| !block.text.is_empty()).collect()
}
