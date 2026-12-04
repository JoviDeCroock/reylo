//! The SQLite migrations of `tests/foreign-keys-on.json` that may turn foreign keys on, and those that
//! can't, held to `turns_foreign_keys_on`.

use reylo_migrate::sql::turns_foreign_keys_on;

#[test]
fn foreign_keys_turned_on_are_the_corpus() {
    let corpus: serde_json::Value = serde_json::from_str(include_str!("foreign-keys-on.json")).unwrap();
    let mut wrong = Vec::new();
    for (key, want) in [("on", true), ("off", false)] {
        for sql in corpus[key].as_array().unwrap().iter().map(|s| s.as_str().unwrap()) {
            if turns_foreign_keys_on(sql) != want {
                wrong.push(format!("{sql:?}: expected {want}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
