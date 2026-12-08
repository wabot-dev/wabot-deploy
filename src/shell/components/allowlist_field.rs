//! The field every allowlist is written in, and what it says about the
//! one saved.
//!
//! A textarea rather than rows with buttons: it submits with scripting
//! off, a list is pasted as often as it is typed, and the note beside each
//! address is the part a person reads when deciding what to remove.

use std::collections::HashMap;

use hypertext::prelude::*;

use crate::domain::values::allowlist::Allowlist;
use crate::shell::auth::field as field_of;
use crate::shell::texts::language::t;

pub const WHO: &str = "who";
const ANYBODY: &str = "anybody";
const NOBODY: &str = "nobody";
const LISTED: &str = "listed";

/// Who may connect to something being made. Its form goes inside a `fields`
/// island, which keeps the list out of sight until it is asked for.
pub fn choice<'a>(label: &'a str) -> impl Renderable + 'a {
    rsx! {
        <label for="who">(label)</label>
        <select id="who" name=(WHO)>
            <option value=(NOBODY) selected>(t("Nobody yet"))</option>
            <option value=(ANYBODY)>(t("Anybody"))</option>
            <option value=(LISTED)>(t("Only these addresses"))</option>
        </select>
        <div class="stack-sm" data-when=(format!("{WHO}={LISTED}"))>
            <textarea id="allowlist" name="allowlist" autocomplete="off" rows="4" class="mono"
                      aria-label=(t("Addresses and ranges")) placeholder="203.0.113.5 office"
                      data-required-when=(format!("{WHO}={LISTED}"))></textarea>
            <p class="field-hint">(t("One address or range per line, and a note after it if you like."))</p>
        </div>
    }
}

/// What [`choice`] was answered with. A form that never drew it sends the
/// list alone.
pub fn chosen(form: &HashMap<String, String>) -> Result<Allowlist, String> {
    match field_of(form, WHO) {
        ANYBODY => Ok(Allowlist::everyone()),
        NOBODY => Ok(Allowlist::default()),
        LISTED if field_of(form, "allowlist").is_empty() => {
            Err("write at least one address or range, or choose another answer".into())
        }
        _ => Allowlist::parse(field_of(form, "allowlist")),
    }
}

/// The field for a list being made, which has nothing to say yet.
pub fn field<'a>(
    id: &'a str,
    name: &'a str,
    label: &'a str,
    list: &'a Allowlist,
) -> impl Renderable + 'a {
    rsx! {
        <label for=(id)>(label)</label>
        (textarea(id, name, list))
    }
}

/// The field for a saved list, which says first whom it lets in.
pub fn saved<'a>(
    id: &'a str,
    name: &'a str,
    label: &'a str,
    list: &'a Allowlist,
) -> impl Renderable + 'a {
    rsx! {
        <label for=(id)>(label)</label>
        (state(list))
        (textarea(id, name, list))
    }
}

fn textarea<'a>(id: &'a str, name: &'a str, list: &'a Allowlist) -> impl Renderable + 'a {
    rsx! {
        <textarea id=(id) name=(name) autocomplete="off" rows="4" class="mono"
                  placeholder="203.0.113.5 office">(list.text())</textarea>
        <p class="field-hint">(t("One address or range per line, and a note after it if you like. \
             Empty lets nobody in. Everyone is 0.0.0.0/0 and ::/0, on two lines."))</p>
    }
}

/// Who the saved list lets in, in a sentence.
pub fn state<'a>(list: &'a Allowlist) -> impl Renderable + 'a {
    rsx! {
        @if list.is_empty() {
            <p class="note">(t("Nobody can connect: the list is empty."))</p>
        } @else if list.is_everyone() {
            <p class="field-hint">(t("Anybody can connect."))</p>
        } @else {
            <p class="field-hint">(t("Only the addresses below can connect."))</p>
        }
    }
}

/// What the edge never refuses, said once where somebody is writing a list.
pub fn always_let_in() -> impl Renderable {
    rsx! {
        <p class="field-hint">(t("This machine itself is always let in, whatever the list says."))</p>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answered(pairs: &[(&str, &str)]) -> Result<Allowlist, String> {
        chosen(
            &pairs
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
        )
    }

    #[test]
    fn the_answer_decides_and_the_list_is_read_only_when_it_is_the_answer() {
        let typed = ("allowlist", "203.0.113.5 office");
        assert!(answered(&[("who", "anybody"), typed])
            .expect("a list")
            .is_everyone());
        assert!(answered(&[("who", "nobody"), typed])
            .expect("a list")
            .is_empty());
        for pairs in [&[("who", "listed"), typed][..], &[typed][..]] {
            assert_eq!(
                answered(pairs).expect("a list"),
                Allowlist::parse(typed.1).expect("a list")
            );
        }
        assert!(
            answered(&[("who", "listed")]).is_err(),
            "nothing was listed"
        );
        assert!(
            answered(&[]).expect("a list").is_empty(),
            "a form that says nothing opens nothing"
        );
    }
}
