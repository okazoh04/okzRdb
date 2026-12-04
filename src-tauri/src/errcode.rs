//! ユーザーに見せるエラーの形。表示文は持たず、「種類と引数」を返す。
//! 文の組み立てはフロント（辞書 errors）で行うため、言語を切り替えても正しく出る。
//! 形式："@@種類" の後に、引数を U+001F（単位区切り）でつなぐ。

const SEP: char = '\u{1f}';

/// 原因のエラー（coded の形でも、DB の生の文でもよい）を後ろに付ける。
/// U+001E で区切り、フロントは原因を先に訳して、最後の引数として埋め込む
pub fn coded_with_cause(key: &str, args: &[&str], cause: &str) -> String {
    format!("{}{CAUSE_SEP}{cause}", coded(key, args))
}

const CAUSE_SEP: char = '\u{1e}';

pub fn coded(key: &str, args: &[&str]) -> String {
    let mut s = format!("@@{key}");
    for a in args {
        s.push(SEP);
        s.push_str(a);
    }
    s
}
