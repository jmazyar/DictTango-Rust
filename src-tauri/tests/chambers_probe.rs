#[path = "../src/mdict.rs"]
mod mdict;

#[test]
fn inspect_chambers() {
    const STEM: &str = "/dictionary/Chambers Dictionary 13th";
    let mdx = mdict::MdictFile::open(format!("{STEM}.mdx").as_ref(), false).unwrap();
    let mdd = mdict::MdictFile::open(format!("{STEM}.mdd").as_ref(), true).unwrap();
    for word in ["apple", "run", "chambers", "dictionary", "hello", "test"] {
        for (i, _) in mdx.keys.iter().enumerate().filter(|(_, key)| key.text.eq_ignore_ascii_case(word)) {
            let html = mdx.record_text(i).unwrap();
            println!("{word}: {}", html.chars().take(5000).collect::<String>());
        }
    }
    for (i, key) in mdd.keys.iter().enumerate().filter(|(_, key)| {
        [".css", ".js", ".html"].iter().any(|extension| key.text.ends_with(extension))
    }) {
        let bytes = mdd.record_bytes(i).unwrap();
        println!("{}: {}", key.text, bytes.len());
        let name = key.text.rsplit(['/', '\\']).next().unwrap();
        std::fs::write(format!("/probe/{name}"), bytes).unwrap();
    }
}
