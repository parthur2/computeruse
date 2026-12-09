use std::sync::LazyLock;

/// 定位器选择（对应 Playwright locator.nth()/first()/last() + strict mode）。
/// `index=None`=首个匹配；`Some(0)`=第一个，`Some(n)`=第 n+1 个（越界返回空）；
/// `strict=true` 时若匹配数≠1 视为错误（ambiguity guard）。
#[derive(Debug, Clone, Default)]
pub struct LocatorSel {
    /// nth 索引（0-based；None=首个/默认）
    pub index: Option<usize>,
    /// strict mode：要求恰好一个匹配，否则 error
    pub strict: bool,
}

impl LocatorSel {
    /// 是否等价于「取第一个、非-strict」（即 no locator refinement）。
    pub fn is_default(&self) -> bool {
        self.index.is_none() && !self.strict
    }
}

/// 网络 mock 规则（对应 Playwright `page.route` 的 fulfill/abort/continue 场景）。
#[derive(Debug, Clone, serde::Deserialize)]
pub struct MockRule {
    /// URL 子串匹配（请求 URL 包含该子串即命中）
    pub pattern: String,
    /// 请求方法（可选，缺省匹配全部）
    #[serde(default)]
    pub method: Option<String>,
    /// mock 响应状态码（缺省 200）
    #[serde(default = "default_mock_status")]
    pub status: u16,
    /// mock 响应体（缺省空）
    #[serde(default)]
    pub body: String,
    /// 响应 Content-Type（缺省 application/json）
    #[serde(default = "default_mock_content_type")]
    pub content_type: String,
    /// 处理动作：fulfill（默认，返回假响应）/ abort（模拟失败）/ continue（放行）
    #[serde(default)]
    pub action: Option<String>,
}

fn default_mock_status() -> u16 {
    200
}

fn default_mock_content_type() -> String {
    "application/json".to_owned()
}

/// 语义化定位方式（对应 Playwright `getByText`/`getByRole`/`getByPlaceholder`/CSS）。
#[derive(Debug, Clone)]
pub enum QueryBy {
    /// 按可见文本精确定位（innerText === text）
    Text(String),
    /// 按角色 + 可选可访问名定位（如 role=button, name=提交）
    Role { role: String, name: Option<String> },
    /// 按 placeholder 定位输入框
    Placeholder(String),
    /// 直接 CSS selector
    Css(String),
    /// 按关联 label 文本定位表单控件（对应 Playwright getByLabel）
    Label(String),
    /// 按 alt 属性定位 img 元素（对应 Playwright getByAltText）
    AltText(String),
    /// 按 title 属性定位元素（对应 Playwright getByTitle）
    Title(String),
    /// 按 data-testid 属性定位元素（对应 Playwright getByTestId）
    TestId(String),
}

/// 共享 JS：在 doc 内解析 selector 为可见元素数组（穿透 open shadow DOM，过滤不可见）。
pub const LOCATOR_SELECT_JS: &str = r#"function locSelect(doc, sel){var m=deepQA(doc,sel);return m.filter(function(e){return e.offsetParent!==null||e===doc.activeElement;});}"#;

/// 共享 JS：按定位器选择（index/strict）从元素数组取目标，返回 {el,count,error}。
pub const LOCATOR_PICK_JS: &str = r#"function locPick(els, idx, strict){var count=els.length;if(strict&&count!==1)return{error:'strict mode violation: '+count+' elements match (expected 1)'};if(count===0)return{error:'no element matches selector'};var i=(idx==null)?0:idx;if(i<0)i+=count;if(i<0||i>=count)return{error:'index '+idx+' out of range (count='+count+')'};return{el:els[i],count:count};}"#;

/// 断言类型（对应 Playwright `expect(...)` 常见断言）。
#[derive(Debug, Clone)]
pub enum Assertion {
    /// 元素可见
    Visible(String),
    /// 元素隐藏（不存在或不可见）
    Hidden(String),
    /// 元素文本包含期望子串
    Text { selector: String, expected: String },
    /// 输入值等于期望
    Value { selector: String, expected: String },
    /// 元素数量等于期望
    Count { selector: String, expected: usize },
    /// 当前 URL 包含子串
    Url(String),
    /// 元素存在
    Exists(String),
    /// 元素可用（非 disabled）
    Enabled(String),
    /// 元素禁用
    Disabled(String),
    /// 复选框/单选选中
    Checked(String),
    /// 元素聚焦（document.activeElement）
    Focused(String),
    /// 元素可编辑（input/textarea/select 非 disabled/readonly）
    Editable(String),
    /// 属性值包含期望
    Attribute {
        selector: String,
        name: String,
        expected: String,
    },
    /// 类名包含期望
    Class { selector: String, expected: String },
    /// 页面标题包含期望
    Title(String),
    /// JS 属性值等于期望
    JsProperty {
        selector: String,
        property: String,
        expected: String,
    },
}

/// 语义化定位的 CSS path 生成器（与快照 selector 一致，供 click/type 复用）。
pub const CSS_PATH_FN: &str = r#"function cssPath(el){if(!(el instanceof Element))return '';const parts=[];while(el&&el.nodeType===Node.ELEMENT_NODE){let sel=el.nodeName.toLowerCase();if(el.id){parts.unshift(sel+'#'+el.id);break;}let nth=1,sib=el;while((sib=sib.previousElementSibling)){if(sib.nodeName.toLowerCase()===sel)nth++;}if(nth>1)sel+=':nth-of-type('+nth+')';parts.unshift(sel);el=el.parentNode;}return parts.join(' > ');}"#;

/// 设备模拟预设（name → {viewport, userAgent, isMobile, hasTouch, deviceScaleFactor}）。
/// 供 `EmulateDevice` 操作按设备名查找，一次性设置 viewport + UA + touch + scale。
pub static DEVICE_PRESETS: LazyLock<Vec<(String, serde_json::Value)>> = LazyLock::new(|| {
    vec![
        ("iPhone 14".into(), serde_json::json!({
            "viewport": {"width": 390, "height": 844},
            "userAgent": "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1",
            "isMobile": true, "hasTouch": true, "deviceScaleFactor": 3.0
        })),
        ("Pixel 7".into(), serde_json::json!({
            "viewport": {"width": 412, "height": 915},
            "userAgent": "Mozilla/5.0 (Linux; Android 14; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36",
            "isMobile": true, "hasTouch": true, "deviceScaleFactor": 2.625
        })),
        ("iPad".into(), serde_json::json!({
            "viewport": {"width": 810, "height": 1080},
            "userAgent": "Mozilla/5.0 (iPad; CPU OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1",
            "isMobile": true, "hasTouch": true, "deviceScaleFactor": 2.0
        })),
        ("MacBook".into(), serde_json::json!({
            "viewport": {"width": 1440, "height": 900},
            "userAgent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
            "isMobile": false, "hasTouch": false, "deviceScaleFactor": 2.0
        })),
        ("Galaxy S23".into(), serde_json::json!({
            "viewport": {"width": 360, "height": 780},
            "userAgent": "Mozilla/5.0 (Linux; Android 13; SM-S911B) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36",
            "isMobile": true, "hasTouch": true, "deviceScaleFactor": 3.0
        })),
        ("iPhone SE".into(), serde_json::json!({
            "viewport": {"width": 375, "height": 667},
            "userAgent": "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1",
            "isMobile": true, "hasTouch": true, "deviceScaleFactor": 2.0
        })),
        ("iPad Pro".into(), serde_json::json!({
            "viewport": {"width": 1024, "height": 1366},
            "userAgent": "Mozilla/5.0 (iPad; CPU OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1",
            "isMobile": true, "hasTouch": true, "deviceScaleFactor": 2.0
        })),
        ("Pixel 7 Pro".into(), serde_json::json!({
            "viewport": {"width": 412, "height": 892},
            "userAgent": "Mozilla/5.0 (Linux; Android 14; Pixel 7 Pro) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36",
            "isMobile": true, "hasTouch": true, "deviceScaleFactor": 2.625
        })),
        ("Surface Pro".into(), serde_json::json!({
            "viewport": {"width": 912, "height": 1368},
            "userAgent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
            "isMobile": false, "hasTouch": true, "deviceScaleFactor": 2.0
        })),
        ("Desktop 1080p".into(), serde_json::json!({
            "viewport": {"width": 1920, "height": 1080},
            "userAgent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
            "isMobile": false, "hasTouch": false, "deviceScaleFactor": 1.0
        })),
    ]
});

/// 点击选项（对应 Playwright `page.click` 的 button/modifiers/position）。
/// 默认（左键、无修饰、无偏移）走快速 JS `.click()`；非默认走 CDP 真实鼠标事件。
#[derive(Debug, Clone, Default)]
pub struct ClickOpts {
    /// 鼠标按钮：left（缺省）/ right / middle
    pub button: Option<String>,
    /// 修饰键列表：alt / ctrl / meta / shift
    pub modifiers: Vec<String>,
    /// 元素内点击偏移 (dx, dy)（相对元素左上角，像素）
    pub offset: Option<(i32, i32)>,
}

impl ClickOpts {
    /// 是否为默认左键点击（可走快速 JS `.click()` 路径）。
    pub fn is_default(&self) -> bool {
        matches!(self.button.as_deref(), None | Some("left"))
            && self.modifiers.is_empty()
            && self.offset.is_none()
    }
}
