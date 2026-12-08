//! A button that asks before it takes something away.

use hypertext::prelude::*;

use crate::shell::texts::language::t;

/// What is about to go, and what goes with it.
///
/// For what cannot be put back as it was. What takes a whole project, a
/// service or a zone asks for its name instead, and what one more click
/// undoes asks nothing.
#[derive(Default, Clone, Copy)]
pub struct Confirm<'a> {
    pub action: &'a str,
    /// The verb, on the button that opens the dialog and on the one in it.
    pub label: &'a str,
    /// The thing's own name.
    pub subject: &'a str,
    pub consequence: &'a str,
    /// A field the form carries, for an action that is one of two.
    pub field: Option<(&'a str, &'a str)>,
}

/// A popover rather than `window.confirm`: it is drawn by the server, in
/// the reader's language, and the form inside it is a form like any other.
pub fn confirm<'a>(ask: Confirm<'a>) -> impl Renderable + 'a {
    let dialog = dialog_id(ask.action);
    rsx! {
        <button type="button" class="btn btn-ghost destructive btn-sm" popovertarget=(&dialog)>
            (ask.label)
        </button>
        <div popover id=(&dialog) class="dialog" role="alertdialog" aria-label=(ask.label)>
            <p class="item-name">(ask.subject)</p>
            <p class="field-hint">(ask.consequence)</p>
            <form method="post" action=(ask.action) class="actions">
                @if let Some((name, value)) = ask.field {
                    <input type="hidden" name=(name) value=(value)>
                }
                <button type="submit" class="btn btn-danger btn-sm">(ask.label)</button>
                <button type="button" class="btn btn-ghost btn-sm" popovertarget=(&dialog)
                        popovertargetaction="hide">(t("Cancel"))</button>
            </form>
        </div>
    }
}

/// One form per action, so the action is what tells two dialogs apart.
fn dialog_id(action: &str) -> String {
    let plain: String = action
        .chars()
        .map(|each| {
            if each.is_ascii_alphanumeric() {
                each
            } else {
                '-'
            }
        })
        .collect();
    format!("confirm{plain}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked() -> String {
        confirm(Confirm {
            action: "/people/ac-1/delete",
            label: "Remove",
            subject: "ana",
            consequence: "It cannot be undone.",
            field: None,
        })
        .render()
        .into_inner()
    }

    #[test]
    fn the_first_click_takes_nothing_away() {
        let drawn = asked();
        let opens = drawn.split("<div popover").next().expect("a button");
        assert!(opens.contains(r#"type="button""#), "{opens}");
        assert!(!opens.contains("<form"), "{opens}");
        assert!(
            drawn.contains(r#"popovertarget="confirm-people-ac-1-delete""#)
                && drawn.contains(r#"id="confirm-people-ac-1-delete""#),
            "{drawn}"
        );
    }

    #[test]
    fn it_says_what_goes_before_it_goes() {
        let drawn = asked();
        assert!(drawn.contains("ana"), "{drawn}");
        assert!(drawn.contains("It cannot be undone."), "{drawn}");
    }

    /// **Shipped otherwise**: a zone with every record in it, and
    /// somebody's account, went at one click. Red is what says a button
    /// takes something away, so a red one that submits is the fault.
    #[test]
    fn a_red_button_asks_first() {
        let mut faults = Vec::new();
        for path in crate::tree::rust_files(&["src"]) {
            let source = std::fs::read_to_string(&path).expect("a source file");
            for (at, _) in source.match_indices("<button") {
                let tag: String = source[at..].chars().take(400).collect();
                let tag = tag.split('>').next().unwrap_or_default();
                if tag.contains("destructive") && tag.contains(r#"type="submit""#) {
                    faults.push(format!("{}: {tag}", path.display()));
                }
            }
        }
        assert!(faults.is_empty(), "{faults:#?}");
    }
}
