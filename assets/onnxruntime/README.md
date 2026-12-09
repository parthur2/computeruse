# OCR 运行时与模型 —— 下载指向标记

本仓库**不收录**任何 `.onnx` / `.dll` / `.so` 二进制文件（根目录 `.gitignore` 已排除）。
这一页是它们的「下载指向」：给出公开可下载的来源地址、字节数、SHA256 和放置位置。

机器可读版本：[`manifest.json`](manifest.json)。

> 所有 URL 与 SHA256 都是 **2026-12-09 实测**的：URL 用 HTTP HEAD 验过可访问且
> `Content-Length` 与记录的字节数一致；SHA256 由实际下载的内容算出来，不是抄上游文档。

## 为什么需要这些

crate 里的 OCR 走 ONNX Runtime 的 **load-dynamic** 模式（`ort = "=2.0.0-rc.15"`，
features `["std", "load-dynamic", "api-31"]`）—— 推理引擎与模型都是**运行时**加载的，
不进编译产物。所以只跑截图 / 点击 / 键盘这类不需要文字识别的动作时，可以完全不装这些；
一旦用到 OCR（`find` / `find_all` / `ocr_table` / `ui_tree`），就必须把下面两样准备好。

## 一、ONNX Runtime（推理引擎）

官方发布：<https://github.com/microsoft/onnxruntime/releases/tag/v1.31.1>

### Windows（x64）

| 项 | 值 |
|---|---|
| 压缩包 | `onnxruntime-win-x64-1.31.1.zip` |
| 地址 | <https://github.com/microsoft/onnxruntime/releases/download/v1.31.1/onnxruntime-win-x64-1.31.1.zip> |
| 字节数 | 82,929,944 |
| SHA256 | `5869e26bb25314375f2d5ef1877e3ea06b1543d6c710e6e4a1ec2f7177ab4b2c` |

```powershell
# 解压后只需要 lib/ 里的两个 dll
$zip = "$env:TEMP\onnxruntime-win-x64-1.31.1.zip"
Invoke-WebRequest -Uri "https://github.com/microsoft/onnxruntime/releases/download/v1.31.1/onnxruntime-win-x64-1.31.1.zip" -OutFile $zip
Expand-Archive -Path $zip -DestinationPath "$env:TEMP\ort" -Force

# 放到可执行文件旁边（exe 同级建 onnxruntime/ 目录）
$dst = ".\onnxruntime"
New-Item -ItemType Directory -Force -Path $dst | Out-Null
Copy-Item "$env:TEMP\ort\onnxruntime-win-x64-1.31.1\lib\onnxruntime.dll" $dst
Copy-Item "$env:TEMP\ort\onnxruntime-win-x64-1.31.1\lib\onnxruntime_providers_shared.dll" $dst
```

| 文件 | 字节数 | SHA256 | 必需 |
|---|---|---|---|
| `onnxruntime.dll` | 17,253,728 | `cb2fa518b18356617f6f9f460c012501da2819ec7e5c1d80bd8f5de20492db0c` | 是 |
| `onnxruntime_providers_shared.dll` | 21,816 | `8cea20be64259950cda8643af0ed42c2a424400fc3bb9bb29f9a35cee6b3419f` | 否 |

`onnxruntime_providers_shared.dll` 是给 CUDA / TensorRT 这类 provider 用的；
纯 CPU 推理时 `onnxruntime.dll` 的导入表里根本没有它，放着无妨。

> ⚠️ **系统前置条件**：`onnxruntime.dll` 依赖 `MSVCP140.dll` / `VCRUNTIME140.dll` /
> `VCRUNTIME140_1.dll`，也就是要装 **Microsoft Visual C++ 2015-2022 Redistributable (x64)**。
> 没装的话报错是「找不到 MSVCP140.dll」而不是「找不到 onnxruntime.dll」。

### Linux（x64）

| 项 | 值 |
|---|---|
| 压缩包 | `onnxruntime-linux-x64-1.31.1.tgz` |
| 地址 | <https://github.com/microsoft/onnxruntime/releases/download/v1.31.1/onnxruntime-linux-x64-1.31.1.tgz> |
| 字节数 | 11,413,655 |
| SHA256 | `c849e36a1ef3e22d4ff217b9d1ce4a3cf5b9467b975610913ae959ad5b16bdc9` |

```bash
curl -LO https://github.com/microsoft/onnxruntime/releases/download/v1.31.1/onnxruntime-linux-x64-1.31.1.tgz
tar xzf onnxruntime-linux-x64-1.31.1.tgz
mkdir -p ./onnxruntime
# 包里是符号链接链：libonnxruntime.so → .so.1 → .so.1.31.1，保留链接关系
cp -a onnxruntime-linux-x64-1.31.1/lib/libonnxruntime.so* ./onnxruntime/
```

| 文件 | 字节数 | SHA256 | 必需 |
|---|---|---|---|
| `libonnxruntime.so` | 符号链接 → `libonnxruntime.so.1` | — | 是 |
| `libonnxruntime.so.1.31.1` | 29,345,384 | `a96f132e5eb5ca04e23a7d2fc1078fb95aa591e8d71d0f237702ece3a1e0f4ea` | 是 |
| `libonnxruntime_providers_shared.so` | 14,632 | `086ec1d5388f64153d9c63470d126693db9a182c8ce236d3a1119068471b8a0d` | 否 |

> Linux 侧只做了下载与哈希校验，**没有实际编译运行验证过**（本机是 Windows）。

## 二、OCR 模型（PP-OCRv3 三件套）

来源仓库：<https://huggingface.co/SWHL/RapidOCR>（该仓库标注 apache-2.0）

模型文件名在代码里是**硬编码**的（`src/computeruse/ocr/engine.rs`），不能改。

```powershell
$models = ".\onnxruntime\models"
New-Item -ItemType Directory -Force -Path $models | Out-Null
$base = "https://huggingface.co/SWHL/RapidOCR/resolve/main"
Invoke-WebRequest -Uri "$base/PP-OCRv3/ch_PP-OCRv3_det_infer.onnx"  -OutFile "$models\ch_PP-OCRv3_det_infer.onnx"
Invoke-WebRequest -Uri "$base/PP-OCRv3/ch_PP-OCRv3_rec_infer.onnx"  -OutFile "$models\ch_PP-OCRv3_rec_infer.onnx"
Invoke-WebRequest -Uri "$base/PP-OCRv1/ch_ppocr_mobile_v2.0_cls_infer.onnx" -OutFile "$models\ch_ppocr_mobile_v2.0_cls_infer.onnx"
```

| 文件 | 作用 | 字节数 | SHA256 |
|---|---|---|---|
| `ch_PP-OCRv3_det_infer.onnx` | 文本检测（DB） | 2,432,880 | `3439588c030faea393a54515f51e983d8e155b19a2e8aba7891934c1cf0de526` |
| `ch_PP-OCRv3_rec_infer.onnx` | 文字识别（CTC，6623 字字典内嵌在模型 metadata 的 `character` 键） | 10,690,752 | `897a3ededb38fee0dae2c1ccee38241f37df202c9509e3abca02e9217c5ee615` |
| `ch_ppocr_mobile_v2.0_cls_infer.onnx` | 文字方向分类（0° / 180°） | 585,532 | `e47acedf663230f8863ff1ab0e64dd2d82b838fceb5957146dab185a89d6215c` |

> **关于来源的坑**：PaddleOCR 官方只发布 `.tar`（里面是 Paddle 格式的
> `inference.pdmodel` / `inference.pdiparams`），**不是 onnx**，不能直接用；
> 官方 `.onnx` 直链实测 404。PyPI 的 `rapidocr_onnxruntime` 最新版（1.4.4）里 det/rec
> 已经换成 **v4** 模型，和本仓要的 v3 不是同一份文件（cls 那份倒是逐字节相同）。
> 上面这个 HuggingFace 源是**三个文件 SHA256 全部实测吻合**的地址。

## 三、放在哪、怎么找

### 目录布局

```
<exeDir>/                          ← memoc_cu.exe 所在目录
├── memoc_cu.exe
└── onnxruntime/
    ├── onnxruntime.dll             ← Windows；Linux 是 libonnxruntime.so
    ├── onnxruntime_providers_shared.dll
    └── models/
        ├── ch_PP-OCRv3_det_infer.onnx
        ├── ch_PP-OCRv3_rec_infer.onnx
        └── ch_ppocr_mobile_v2.0_cls_infer.onnx
```

### 查找顺序（代码里的实际逻辑）

动态库（`src/computeruse/ocr/engine.rs` → `runtime_dll`）：

1. `$MEMOC_ORT_DLL` —— 指向 dll / .so 文件本身的绝对路径
2. `<exeDir>/onnxruntime/`
3. `<exeDir>/../onnxruntime/`
4. `<exeDir>/`

模型目录（同文件 → `model_dir`）：

1. `$MEMOC_ORT_MODELS` —— 目录路径
2. `<exeDir>/onnxruntime/models/`
3. `<exeDir>/../onnxruntime/models/`

两处都找不到时报错码 `ocr_ort_missing` / `ocr_models_missing`，
错误信息里会写清楚已经查过哪些位置。

## 四、校验

下载完对一遍哈希：

```powershell
Get-FileHash -Algorithm SHA256 .\onnxruntime\onnxruntime.dll
Get-ChildItem .\onnxruntime\models\*.onnx | Get-FileHash -Algorithm SHA256
```

```bash
sha256sum ./onnxruntime/libonnxruntime.so.1.31.1 ./onnxruntime/models/*.onnx
```

对不上就是下载被截断或被中间环节改了，重新下载。
