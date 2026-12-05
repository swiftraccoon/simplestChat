//! Shared assertions for recorded command and image policy outcomes.

use crate::document::Document;

pub(crate) fn text<'a>(case: &'a Document, name: &str) -> &'a str {
    let held = case.get(name).and_then(Document::text);
    held.unwrap_or_else(|| panic!("no text {name}"))
}

/// What a case came to there: what was held, the refusal, or the class of
/// what the reference's interpreter raised.
pub(crate) fn there(case: &Document) -> String {
    let result = case.get("result").expect("a result");
    if let Some(held) = result.get("held") {
        return format!("held {}", held.pretty());
    }
    if let Some(words) = result.get("refused").and_then(Document::text) {
        return format!("refused {words}");
    }
    format!("RAISED {}", text(result, "raised"))
}

pub(crate) fn here(came: crate::Result<Document>) -> String {
    match came {
        Ok(held) => format!("held {}", held.pretty()),
        Err(fault) => format!("refused {fault}"),
    }
}

/// What the reference did with the cases that come to something else here.
#[derive(Clone, Copy)]
pub(crate) enum There {
    /// It failed in its interpreter's words.
    Raised,
    /// It took them.
    #[cfg(feature = "image")]
    Held,
    /// It refused them in other words.
    #[cfg(feature = "image")]
    Refused,
}

/// Hold every case to the recording, but for those that `tables` name with
/// the code that refuses them here and what the reference did instead.
/// Answers how many came to the same held, the same refusal, and to a
/// refusal here where the reference raised, held and refused otherwise.
pub(crate) fn tallied(
    all: Vec<(String, String, String)>,
    tables: &[(&[(&str, &str)], There)],
) -> [usize; 5] {
    let mut tally = [0; 5];
    for (name, here, there) in all {
        let found = tables.iter().find_map(|(table, kind)| {
            let found = table.iter().find(|(other, _)| *other == name);
            found.map(|(_, code)| (*code, *kind))
        });
        let Some((code, kind)) = found else {
            assert_eq!(here, there, "{name}");
            tally[usize::from(here.starts_with("refused "))] += 1;
            continue;
        };
        assert_eq!(here, format!("refused {code}"), "{name}");
        let (prefix, slot) = match kind {
            There::Raised => ("RAISED ", 2),
            #[cfg(feature = "image")]
            There::Held => ("held ", 3),
            #[cfg(feature = "image")]
            There::Refused => ("refused ", 4),
        };
        assert!(there.starts_with(prefix) && here != there, "{name}");
        tally[slot] += 1;
    }
    tally
}
