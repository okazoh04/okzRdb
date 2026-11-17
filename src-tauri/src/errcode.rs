//! ユーザーに見せるエラーの形。表示文は持たず、「種類と引数」を返す。
//! 文の組み立てはフロント（辞書 errors）で行うため、言語を切り替えても正しく出る。
//! 形式："@@種類" の後に、引数を U+001F（単位区切り）でつなぐ。

const SEP: char = '\u{1f}';

pub fn coded(key: &str, args: &[&str]) -> String {
    let mut s = format!("@@{key}");
    for a in args {
        s.push(SEP);
        s.push_str(a);
    }
    s
}
