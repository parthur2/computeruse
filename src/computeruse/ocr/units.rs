//! 单位别名表与文本/数值归一化：粘连单位拆分、纯数字串去空格、多次观测取共识。
//! 另含 Python 语义的 round（四舍六入五成双），Rust 的 f64::round 是四舍五入远离零，两者不同。

use std::cmp::Ordering;

/// 单位别名 → 规范写法；顺序与 Python 的 UNIT_ALIASES 一致（正则交替按此顺序匹配）。
pub const UNIT_ALIASES: [(&str, &str); 26] = [
    ("mmo1/L", "mmol/L"),
    ("mmol1/L", "mmol/L"),
    ("mmol/L", "mmol/L"),
    ("mmol/l", "mmol/L"),
    ("umo1/L", "umol/L"),
    ("μmol/L", "umol/L"),
    ("umol/L", "umol/L"),
    ("10^12/L", "10^12/L"),
    ("10^9/L", "10^9/L"),
    ("10 9/L", "10^9/L"),
    ("10 12/L", "10^12/L"),
    ("mIU/L", "mIU/L"),
    ("mIu/L", "mIU/L"),
    ("IU/L", "IU/L"),
    ("U/L", "U/L"),
    ("U/l", "U/L"),
    ("u/L", "U/L"),
    ("mg/dL", "mg/dL"),
    ("g/dL", "g/dL"),
    ("ng/mL", "ng/mL"),
    ("pg/mL", "pg/mL"),
    ("g/L", "g/L"),
    ("mL/min", "mL/min"),
    ("fL", "fL"),
    ("pg", "pg"),
    ("%", "%"),
];

/// 拆分「数值/范围 + 单位」粘连串；拆不出时单位为空串。
/// 参数 text：待拆分文本（拆不出时原样返回）；返回 (值, 规范单位)。
pub fn split_unit(text: &str) -> (String, String) {
    match unit_suffix(text.trim()) {
        Some((value, unit)) if !value.is_empty() => (value, unit),
        _ => (text.to_owned(), String::new()),
    }
}

/// 找出文本尾部的单位别名；返回 (前缀, 规范单位)。
/// 参数 text：已去空白的文本（对应 Python 正则 `^(.*?)\s*(别名)$`）。
fn unit_suffix(text: &str) -> Option<(String, String)> {
    let chars: Vec<char> = text.chars().collect();
    let limit = chars.iter().position(|item| *item == '\n').unwrap_or(chars.len());
    for prefix in 0..=limit {
        let mut index = prefix;
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        let rest: String = chars[index..].iter().collect();
        if let Some((_, canonical)) = UNIT_ALIASES.iter().find(|item| item.0 == rest.as_str()) {
            let value: String = chars[..prefix].iter().collect();
            return Some((value.trim().to_owned(), (*canonical).to_owned()));
        }
    }
    None
}

/// 纯数字/符号串去掉 OCR 误插的多余空格；含文字的原样保留。
/// 参数 text：原始格内文本；返回归一化后的文本。
pub fn normalize_cell(text: &str) -> String {
    let stripped = text.trim();
    if !stripped.is_empty() && is_symbolic_number(stripped) {
        let squeezed: String = stripped.chars().filter(|item| !item.is_whitespace()).collect();
        return squeezed.replace('．', ".");
    }
    stripped.to_owned()
}

/// 是否是「数字 + 符号」串（对应 Python 的 `^[\d\s.．,，~～\-<>≤≥+/]+$`）。
/// 参数 text：已去空白的文本。
fn is_symbolic_number(text: &str) -> bool {
    text.chars().all(|item| {
        item.is_numeric()
            || item.is_whitespace()
            || matches!(
                item,
                '.' | '．' | ',' | '，' | '~' | '～' | '-' | '<' | '>' | '≤' | '≥' | '+' | '/'
            )
    })
}

/// 一格的多次观测取共识：按票数取多数，平票时取最高分。
/// 参数 votes：同一格的 (文本, 分数) 观测序列；返回 (文本, 分, 支持数, 总票数)。
pub fn consensus(votes: &[(String, f32)]) -> (String, f32, usize, usize) {
    if votes.is_empty() {
        return (String::new(), 0.0, 0, 0);
    }
    let mut stats: Vec<(String, (usize, f32))> = Vec::new();
    for (text, score) in votes {
        match stats.iter_mut().find(|(key, _)| key == text) {
            Some(entry) => {
                entry.1 .0 += 1;
                entry.1 .1 = entry.1 .1.max(*score);
            }
            None => stats.push((text.clone(), (1, *score))),
        }
    }
    let mut best = &stats[0];
    for item in stats.iter().skip(1) {
        if item.1 .0 > best.1 .0 || (item.1 .0 == best.1 .0 && item.1 .1 > best.1 .1) {
            best = item;
        }
    }
    (normalize_cell(&best.0), best.1 .1, best.1 .0, votes.len())
}

/// Python 语义的 round(value, digits)：按精确十进制四舍六入五成双。
/// 参数 value：待取整的数；digits：小数位数（0 = 取整）；返回取整后的值。
pub fn round_half_even(value: f64, digits: i32) -> f64 {
    if !value.is_finite() {
        return value;
    }
    let places = digits.max(0) as usize;
    let text = format!("{:.*}", places + 40, value);
    let (sign, body) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text.as_str()),
    };
    let (integer, fraction) = body.split_once('.').unwrap_or((body, ""));
    let kept: String = format!("{integer}{}", fraction.chars().take(places).collect::<String>());
    let rest: String = fraction.chars().skip(places).collect();
    let half = format!("5{}", "0".repeat(rest.len().saturating_sub(1)));
    let odd = kept
        .chars()
        .last()
        .and_then(|item| item.to_digit(10))
        .map(|digit| digit % 2 == 1)
        .unwrap_or(false);
    let rounded = match rest.as_str().cmp(half.as_str()) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => odd,
    };
    let digits = if rounded { increment_digits(&kept) } else { kept };
    rebuild(sign, integer.len(), &digits, places)
}

/// 十进制数字串加一（带进位）。
/// 参数 digits：纯数字串；返回加一后的串。
fn increment_digits(digits: &str) -> String {
    let mut chars: Vec<char> = digits.chars().collect();
    let mut index = chars.len();
    loop {
        if index == 0 {
            chars.insert(0, '1');
            break;
        }
        index -= 1;
        if chars[index] == '9' {
            chars[index] = '0';
        } else {
            chars[index] = char::from(b'0' + (chars[index] as u8 - b'0' + 1));
            break;
        }
    }
    chars.into_iter().collect()
}

/// 把取整后的数字串还原成数值（小数点位置由整数位数与小数位数决定）。
/// 参数 sign：符号；split：原整数位数；digits：取整后的数字串；places：小数位数。
fn rebuild(sign: &str, split: usize, digits: &str, places: usize) -> f64 {
    let grew = digits.len() > split + places;
    let (integer_part, fraction_part) = if grew {
        (&digits[..split + 1], &digits[split + 1..])
    } else {
        (&digits[..split], &digits[split..])
    };
    let mut out = String::from(sign);
    out.push_str(integer_part);
    if places > 0 {
        out.push('.');
        out.push_str(fraction_part);
        for _ in fraction_part.len()..places {
            out.push('0');
        }
    }
    out.parse::<f64>().unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(values: &[(&str, f32)]) -> Vec<(String, f32)> {
        values.iter().map(|(text, score)| ((*text).to_owned(), *score)).collect()
    }

    #[test]
    fn split_unit_matches_python() {
        assert_eq!(split_unit("1.00~1.66mmol/L"), ("1.00~1.66".into(), "mmol/L".into()));
        assert_eq!(split_unit("5.40"), ("5.40".into(), String::new()));
        assert_eq!(split_unit("313 umol/L"), ("313".into(), "umol/L".into()));
        assert_eq!(split_unit("5 mg/dL"), ("5".into(), "mg/dL".into()));
        assert_eq!(split_unit("1.0 10 9/L"), ("1.0".into(), "10^9/L".into()));
        assert_eq!(split_unit("mmol/L"), ("mmol/L".into(), String::new()));
        assert_eq!(split_unit("15.4 pg"), ("15.4".into(), "pg".into()));
        assert_eq!(split_unit("5 u/L"), ("5".into(), "U/L".into()));
        assert_eq!(split_unit("1.00 mmol/L 酶法"), ("1.00 mmol/L 酶法".into(), String::new()));
    }

    #[test]
    fn normalize_cell_matches_python() {
        assert_eq!(normalize_cell("15. 4"), "15.4");
        assert_eq!(normalize_cell("15. 4 mmol/L"), "15. 4 mmol/L");
        assert_eq!(normalize_cell("  12.3  "), "12.3");
        assert_eq!(normalize_cell("abc"), "abc");
        assert_eq!(normalize_cell("1．5"), "1.5");
        assert_eq!(normalize_cell("1,234"), "1,234");
    }

    #[test]
    fn consensus_matches_python() {
        assert_eq!(consensus(&[]), (String::new(), 0.0, 0, 0));
        assert_eq!(
            consensus(&texts(&[("5.4", 0.8), ("5.4", 0.6), ("5,4", 0.9)])),
            ("5.4".into(), 0.8, 2, 3)
        );
        assert_eq!(consensus(&texts(&[("a", 0.5), ("b", 0.5)])), ("a".into(), 0.5, 1, 2));
        assert_eq!(
            consensus(&texts(&[("15. 4", 0.4), ("15. 4", 0.7)])),
            ("15.4".into(), 0.7, 2, 2)
        );
    }

    #[test]
    fn round_half_even_matches_python() {
        assert_eq!(round_half_even(2.5, 0), 2.0);
        assert_eq!(round_half_even(3.5, 0), 4.0);
        assert_eq!(round_half_even(-2.5, 0), -2.0);
        assert_eq!(round_half_even(0.12345, 4), 0.1235);
        assert_eq!(round_half_even(0.1234, 4), 0.1234);
        // 1.99995 的双精度值略低于中点 ⇒ Python round 给 1.9999；2.675 同理给 2.67。
        assert_eq!(round_half_even(1.99995, 4), 1.9999);
        assert_eq!(round_half_even(2.675, 2), 2.67);
        assert_eq!(round_half_even(0.0, 4), 0.0);
    }
}
