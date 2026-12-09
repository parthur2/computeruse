//! 数值口径：与 Python 语义对齐的取整与截断。
//! Python 的 round() 是「四舍六入五成双」，Rust 的 f64::round() 不是，必须自己实现。

/// 四舍六入五成双取整（对齐 Python 的 round()）。
///
/// 参数：value 为待取整的浮点数（正负皆可）。
pub fn round_half_even(value: f64) -> f64 {
    let floor = value.floor();
    let fraction = value - floor;
    if fraction > 0.5 {
        floor + 1.0
    } else if fraction < 0.5 {
        floor
    } else if (floor as i64) % 2 == 0 {
        floor
    } else {
        floor + 1.0
    }
}

/// 截断取整（对齐 Python 的 int()）。
///
/// 参数：value 为待截断的浮点数。
pub fn truncate(value: f64) -> i64 {
    value.trunc() as i64
}
