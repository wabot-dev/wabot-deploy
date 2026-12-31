//! The chrome every console page shares, and the CSS it needs.
//!
//! One place, because a header that drifts between pages is how a
//! console starts feeling like three consoles.

use hypertext::prelude::*;

use crate::shell::assets;
use crate::shell::texts::language::t;

/// Declare the head every console page needs.
///
/// Called by each view rather than by a layout function, because the
/// framework assembles the document and a view's only way in is the
/// render scope.
pub fn head(title_text: &str) {
    use wabot::ui::hypertext::{link, script, style, title};

    title(format!("{title_text} · wabot-deploy"));

    for font in assets::PRELOAD_FONTS {
        link([
            ("rel", "preload"),
            ("as", "font"),
            ("type", "font/woff2"),
            ("crossorigin", "anonymous"),
            ("href", &format!("{}/{font}", assets::MOUNT)),
        ]);
    }
    style(assets::href("wabot.css"));
    style(assets::href("console.css"));
    // Deferred by being a module, so it runs after the document is
    // parsed and finds the forms it is about.
    script(assets::href("console.js"));
    link([
        ("rel", "icon"),
        ("type", "image/png"),
        ("href", &assets::href("favicon.png")),
    ]);
}

/// This page keeps itself up to date: the browser asks for it again every
/// couple of seconds and changes what changed.
///
/// So a page that calls this is drawn often, and one that shows something
/// **once** — a secret, the terms of a token — must not.
pub fn live() {
    wabot::ui::live(std::time::Duration::from_secs(2));
}

/// A moment, as a moment.
///
/// **The exception the comment below names.** Everywhere else on this
/// console a time answers "did that just happen", and relative is the
/// better answer. A recovery window is the one place it is not: somebody
/// reading it is about to *type a time* — "restore to 14:32" — and
/// "between 3 days ago and 2 minutes ago" cannot be typed into anything.
///
/// UTC, and labelled. The node keeps UTC, the operator may not, and a
/// timestamp with no zone on the page somebody uses to choose a recovery
/// point is an hour of somebody's data decided by a guess.
pub fn exactly(at_ms: i64) -> String {
    let Ok(moment) = time::OffsetDateTime::from_unix_timestamp(at_ms / 1000) else {
        return "an unreadable time".into();
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02} UTC",
        moment.year(),
        u8::from(moment.month()),
        moment.day(),
        moment.hour(),
        moment.minute(),
    )
}

/// A moment, as somebody would type it back.
///
/// The same shape `backup::parse_target` reads and `exactly` prints,
/// minus the zone label — because this one goes into a field, and a field
/// whose placeholder carries a word the parser refuses is a form that
/// teaches the wrong thing. The page says UTC beside it.
pub fn typed(at_ms: i64) -> String {
    let Ok(moment) = time::OffsetDateTime::from_unix_timestamp(at_ms / 1000) else {
        return String::new();
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        moment.year(),
        u8::from(moment.month()),
        moment.day(),
        moment.hour(),
        moment.minute(),
    )
}

/// A moment, as how long ago it was.
///
/// Relative rather than absolute because every reader of this console
/// is looking at a machine, not a calendar: "4 minutes ago" answers
/// "did that just happen" without anybody working out what time zone
/// the node keeps. Absolute dates are for release notes, which come
/// with their own.
pub fn when(at_ms: i64) -> String {
    crate::shell::texts::sentences::ago((crate::shell::state::now_ms() - at_ms) / 1000)
}

/// The error strip a form shows when the node refused it.
pub fn error_note(message: &str) -> impl Renderable + '_ {
    rsx! {
        <p class="form-error" role="alert"><strong>(t("Error: "))</strong>(message)</p>
    }
}

#[cfg(test)]
const CSS: &str = include_str!("../../../assets/console.css");

#[cfg(test)]
mod tests {
    /// No page offers a button back to where it came from.
    ///
    /// **The breadcrumb above the title is the way back**, and one thing
    /// must not be doable two ways — a second control for it reads as a
    /// second destination. This was reported three times: a "Back to
    /// project" button on a service, a "Back to service" on its settings,
    /// and before those the duplicated create buttons on an empty project.
    /// Three reports of one principle is where a rule earns a test.
    ///
    /// It reads the console's own sources, so a fourth one fails here
    /// rather than in somebody's screenshot. `Cancel` on a form is a
    /// different thing and stays: it abandons an edit, which the
    /// breadcrumb does not say anything about.
    #[test]
    fn no_page_offers_a_way_back_the_breadcrumb_already_is() {
        let mut found = Vec::new();
        let mut ghosts = 0;
        for path in crate::tree::rust_files(&["src/shell", "src/web", "src/features"]) {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let source = std::fs::read_to_string(&path).expect("read");
            for (number, line) in source.lines().enumerate() {
                let trimmed = line.trim_start();
                // Only what a page renders. A comment saying where a
                // handler redirects to is prose about the same subject
                // and not a control.
                if trimmed.starts_with("//") {
                    continue;
                }
                // **The style, not the words.** This asked for the
                // phrase `Back to` and so missed `All nodes` on a node's
                // page — the fourth report, and the one that proved the
                // shape CLAUDE.md keeps naming: a guard that enumerates
                // its inputs is right until somebody adds an input. There
                // is no end to the ways to spell "go up".
                //
                // What every one of them has in common is the quietest
                // style in the system. So: a link rendered as a ghost
                // button is a way back, unless its label is one of the
                // exceptions below.
                //
                // It can be wrong in the safe direction. A tertiary
                // *forward* link would fail here and want a sentence
                // saying why it is not a way back — which is the right
                // friction for this control, since the alternative has now
                // shipped four times.
                const NOT_A_WAY_BACK: &[&str] = &[
                    // Abandons an edit, which the breadcrumb says nothing
                    // about. Named in the original rule.
                    "Cancel",
                ];
                let ghost = trimmed.starts_with("<a class=\"btn btn-ghost\"");
                ghosts += usize::from(ghost);
                if ghost && !NOT_A_WAY_BACK.iter().any(|label| line.contains(label)) {
                    found.push(format!("{name}:{}", number + 1));
                }
            }
        }
        // **It read nothing for months.** It scanned the controllers, and
        // the pages that draw these links had moved out of them; with no
        // floor, finding no link passed. It counts the ones it sees now.
        assert!(
            ghosts > 2,
            "the scan saw {ghosts} ghost links, so it is reading the wrong place"
        );
        assert!(
            found.is_empty(),
            "these render a way back the breadcrumb already is: {found:?}"
        );
    }

    /// The design system's `button[type="submit"]` outranks its own
    /// variant classes, so a submit that asks to be secondary or ghost
    /// comes out primary black. Every form button on this console is a
    /// submit, which made almost the whole interface shout. These
    /// overrides are what put that back — losing them is silent.
    /// A `<pre>` is the one dark surface on the console, and the
    /// design system's single global `::selection` paints near-black
    /// text on it. An invitation link nobody can see while selecting
    /// it is one they cannot copy.
    /// The framework's wrappers are unknown elements, so a browser lays
    /// them out inline and unstyled — and a page with an island puts its
    /// whole body inside one. Without this the page's sections stop
    /// being children of `.shell`, the stack gap never applies between
    /// them, and the title row sits flush against the first card. It was
    /// like that on every island page until somebody looked at one.
    ///
    /// Losing this rule is silent in exactly the same way, which is why
    /// it is asserted rather than trusted.
    #[test]
    fn the_frameworks_wrappers_do_not_break_the_page_stack() {
        let rule = super::CSS
            .split("wabot-island")
            .nth(1)
            .expect("the wrappers are styled");
        assert!(
            rule.contains("wabot-outlet"),
            "only one of the two: {rule:.80}"
        );
        assert!(
            rule.split('}')
                .next()
                .unwrap_or_default()
                .contains("display: contents"),
            "they generate a box again: {rule:.120}"
        );
    }

    #[test]
    fn a_dark_surface_has_its_own_selection_colour() {
        assert!(super::CSS.contains("pre ::selection"));
        assert!(super::CSS.contains("pre::selection"));
    }

    /// Dark mode is written twice — once for the toggle and once for
    /// the operating system's preference — because a media query cannot
    /// set an attribute. So a correction made in one scope is invisible
    /// to half the people using the console, and which half depends on
    /// whether they ever touched the toggle. Four tokens were in that
    /// state at once: the semantic set, which meant a running badge kept
    /// its light-mode colours on a dark page.
    ///
    /// Both blocks are in `assets/wabot.css` now, which is where a token
    /// is defined. This reads the stylesheet the pages actually load —
    /// not a copy of it — so the file being editable does not make it
    /// unguarded.
    /// A button that is only an icon still has a name to read out.
    ///
    /// The copy control was the translated word `Copy`; it is a glyph now,
    /// on Jorge's ask, and a glyph is nothing to a screen reader and
    /// nothing to hover. So the word moved to `aria-label` rather than
    /// being dropped — the one cost of the icon, and the one that is easy
    /// to lose in a later simplification of the island.
    ///
    /// Read out of the asset because that is what the node serves. There
    /// is no JavaScript in the test suite, so this is the only place the
    /// claim can be made at all.
    #[test]
    fn the_copy_button_has_a_name_and_not_only_a_glyph() {
        let script = include_str!("../../../assets/console.js");
        let island = script
            .split("wabot.island('copy'")
            .nth(1)
            .expect("the copy island");
        // Up to the next island, so a name set somewhere else cannot pass
        // for this one.
        let island = island.split("wabot.island(").next().expect("its body");

        // The *set*, not any mention: a first version of this asked for
        // `aria-label` anywhere in the island and passed with the
        // assignment deleted, because reading the attribute back mentions
        // it too. A test that survives the deletion it exists to catch is
        // worse than none.
        assert!(
            island.contains(concat!("setAttribute('", "aria-label'")),
            "an icon with nothing to read out: {island}"
        );
        // An icon rather than a word — the glyph is a constant above, so
        // the island is asked about the glyph and the file about the SVG.
        assert!(
            island.contains("COPY_GLYPH"),
            "the button renders no glyph: {island}"
        );
        let glyph = script
            .split("COPY_GLYPH =")
            .nth(1)
            .expect("the glyph")
            .split(';')
            .next()
            .expect("its value");
        assert!(glyph.contains("<svg"), "and the glyph is not one: {glyph}");
        assert!(
            glyph.contains("currentColor"),
            "an icon that does not follow the theme: {glyph}"
        );
        // The translated strings still reach it. The markup carries them,
        // and dropping them would leave the English fallback on a Spanish
        // page — which `every_string_the_console_asks_for_is_translated`
        // cannot see, because the words are attributes rather than text.
        assert!(
            island.contains("copyLabel") && island.contains("copiedLabel"),
            "the translated words are gone: {island}"
        );
    }

    #[test]
    fn the_two_dark_palettes_agree() {
        let sheet = include_str!("../../../assets/wabot.css");
        let chosen = tokens(sheet, "[data-theme='dark'] {");
        let followed = tokens(sheet, ".app-shell:not([data-theme='light']) {");
        assert!(!chosen.is_empty(), "the explicit dark block was not found");

        for (name, value) in &chosen {
            let there = followed.iter().find(|(other, _)| other == name);
            assert_eq!(
                there.map(|(_, value)| value.as_str()),
                Some(value.as_str()),
                "{name} differs between the two dark scopes"
            );
        }
    }

    /// The custom properties a block declares, comments stripped and
    /// whitespace flattened, so two spellings of the same colour
    /// compare equal.
    #[cfg(test)]
    fn tokens(css: &str, selector: &str) -> Vec<(String, String)> {
        let body = css
            .split(selector)
            .nth(1)
            .expect("the block is there")
            .split('}')
            .next()
            .expect("the block closes");

        let mut plain = String::new();
        let mut rest = body;
        while let Some(start) = rest.find("/*") {
            plain.push_str(&rest[..start]);
            let end = rest[start..].find("*/").expect("the comment closes");
            rest = &rest[start + end + 2..];
        }
        plain.push_str(rest);

        plain
            .split(';')
            .filter_map(|declaration| declaration.split_once(':'))
            .map(|(name, value)| {
                (
                    name.trim().to_string(),
                    value.split_whitespace().collect::<Vec<_>>().join(" "),
                )
            })
            .filter(|(name, _)| name.starts_with("--"))
            .collect()
    }

    /// A submit with a variant class must not be styled as primary.
    ///
    /// `button[type='submit']` is 0,1,1 and `.btn-secondary` is 0,1,0,
    /// so the bare selector wins and every submit came out black
    /// whatever it asked for — on a console where almost every action
    /// is a form, almost every button was shouting.
    ///
    /// It was patched by restating each variant at a higher
    /// specificity, which had to be repeated for each new one and was
    /// checked here by name. The cause is fixed instead: `:not([class])`
    /// on the primary selector, which is the idiom the design system's
    /// own secondary rule already used. So what this asserts is the
    /// guard, not the patches — a variant added tomorrow is covered
    /// without touching this test.
    #[test]
    fn a_classed_submit_is_not_the_primary_button() {
        let sheet = include_str!("../../../assets/wabot.css");
        for rule in sheet.split('}') {
            let Some((selectors, body)) = rule.split_once('{') else {
                continue;
            };
            // Only the rules that *paint*. `:disabled` reaches every
            // submit on purpose — it sets opacity and a cursor, which
            // a disabled button of any variant should have, and there
            // is nothing there for a variant to want back.
            if !body.contains("background") && !body.contains("color") {
                continue;
            }
            for selector in selectors.split(',') {
                let selector = selector.trim();
                assert!(
                    !selector.starts_with("button[type='submit']")
                        || selector.contains(":not([class])"),
                    "{selector:?} paints every submit, variants included"
                );
            }
        }
    }
    /// **A button never changes size.** Rule 8.
    ///
    /// It moves whatever is beside it, and on a row of controls it moves
    /// the one somebody was about to press. This reads both stylesheets
    /// — the design system's and this console's — and refuses any rule
    /// about a button that transitions or animates a property with a
    /// size in it.
    ///
    /// It is expressed as a fact about the declaration rather than a
    /// list of the rules that exist today, so a new button variant is
    /// covered without touching this test.
    #[test]
    fn nothing_about_a_button_animates_a_dimension() {
        const SIZED: [&str; 8] = [
            "width",
            "height",
            "padding",
            "margin",
            "font-size",
            "transform",
            "scale",
            "all",
        ];
        let mut checked = 0;
        for (name, sheet) in [
            (
                "assets/wabot.css",
                include_str!("../../../assets/wabot.css"),
            ),
            ("console.css", super::CSS),
        ] {
            for rule in sheet.split('}') {
                let Some((selectors, body)) = rule.split_once('{') else {
                    continue;
                };
                if !selectors.contains("button") && !selectors.contains(".btn") {
                    continue;
                }
                // The comment above a rule is part of the split, and
                // printing it whole buries the selector the reader needs.
                let named = selectors.trim().lines().last().unwrap_or_default().trim();
                checked += 1;
                for line in body.lines() {
                    let line = line.trim();
                    let moving = line.starts_with("transition:") || line.starts_with("animation:");
                    if !moving {
                        continue;
                    }
                    for property in SIZED {
                        assert!(
                            !line.contains(property),
                            "{name}: {named:?} moves {property:?} — a button keeps its size"
                        );
                    }
                }
            }
        }
        assert!(
            checked > 10,
            "the scan found {checked} button rules, so it is reading the wrong place"
        );
    }

    /// **An icon-only button is spelled one way**, because the rule that
    /// withholds the check mark from it is keyed on that word.
    ///
    /// It was spelled two: the play and stop controls said `.icon` while
    /// every other icon-only button said `.btn-icon`. So a check mark
    /// landed beside a stop square — the control read as two things, and
    /// the CSS that was supposed to prevent it was looking at the other
    /// name. Reported by Jorge, from the page.
    #[test]
    fn an_icon_only_button_is_spelled_one_way() {
        let mut read = 0;
        let mut wrong: Vec<String> = Vec::new();
        for path in crate::tree::rust_files(&["src/shell", "src/web", "src/features"]) {
            read += 1;
            for line in std::fs::read_to_string(&path).expect("read").lines() {
                let Some(rest) = line.split_once("class=\"") else {
                    continue;
                };
                let Some((classes, _)) = rest.1.split_once('"') else {
                    continue;
                };
                let named = classes.split_whitespace().any(|word| word == "icon");
                if named {
                    wrong.push(format!("{classes:?}"));
                }
            }
        }
        assert!(
            read > 30,
            "the scan read {read} view files, so it is reading the wrong place"
        );
        assert!(
            wrong.is_empty(),
            "an icon-only button is `btn-icon`, not `icon`: {wrong:#?}"
        );
    }
    /// **The mark takes the button's own colour.**
    ///
    /// It was a fixed `--c-success-fg` green and `--c-danger-fg` red,
    /// which read on a pale card and vanished on the black primary
    /// button — where almost every confirmed action in this console
    /// happens. Reported by Jorge.
    ///
    /// `currentColor` rather than a rule per variant: three of the five
    /// are dark with light text and two are light with dark text, and a
    /// list of the three would be the fault this project has paid for
    /// five times, right until somebody adds a sixth.
    ///
    /// **And the label must be hidden by `visibility`, not by colour.**
    /// Blanking the colour blanks `currentColor` with it, so the check
    /// would be drawn in the same nothing as the label — a button that
    /// reports by going blank. That is why this asserts both halves: one
    /// without the other is invisible feedback.
    #[test]
    fn the_mark_on_a_button_is_the_colour_of_its_own_text() {
        let (mut marks, mut hides) = (0, 0);
        for rule in super::CSS.split('}') {
            let Some((selectors, body)) = rule.split_once('{') else {
                continue;
            };
            if !selectors.contains("data-wabot-state") {
                continue;
            }
            let named = selectors.trim().lines().last().unwrap_or_default().trim();
            if named.contains("::after") {
                marks += 1;
                assert!(
                    !body.contains("--c-"),
                    "{named:?} gives the mark a fixed colour; it takes the button's"
                );
                continue;
            }
            // The rule that hides the label, recognised by the job it
            // does rather than by the property it uses — naming the
            // property would only ever catch the mistake this was
            // written after, and there have been two of those.
            if !selectors.contains("done") || !selectors.contains("failed") {
                continue;
            }
            hides += 1;
            assert!(
                body.contains("-webkit-text-fill-color: transparent"),
                "{named:?} hides the label some other way. `visibility` takes the \
                 background with it and `color` takes `currentColor` with it — \
                 both shipped, and both left nothing on the button"
            );
        }
        assert!(
            marks >= 3 && hides == 1,
            "found {marks} rules drawing the mark and {hides} hiding the label, \
             so this is reading the wrong place"
        );
    }
    /// **A copyable block sits in a `.dsn-line`.**
    ///
    /// The island appends the button as a *sibling* of the block, so
    /// that rule is the whole of what makes the pair a row: without it
    /// the button lays itself out underneath, a full-width bar the width
    /// of the card. It shipped that way on the page that shows a secret
    /// once, and Jorge found it by opening it — nothing here can see a
    /// layout.
    ///
    /// So this asserts the one structural fact that stops it: every
    /// `data-copy` in the views has `dsn-line` in the markup that
    /// encloses it. It reads the directories, not a list of the files
    /// that happen to have one today.
    #[test]
    fn a_copyable_block_sits_in_a_row() {
        let mut loose: Vec<String> = Vec::new();
        let mut found = 0;
        for path in crate::tree::rust_files(&["src/shell", "src/web", "src/features"]) {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let source = std::fs::read_to_string(&path).expect("read");
            // Per block rather than per file: a file with two and a
            // wrapper for one of them would pass a file-wide check.
            // Assembled, or the scan finds its own predicate now that it
            // reads the layouts this test lives in.
            for (index, _) in source
                .match_indices(concat!("data-", "copy\n"))
                .chain(source.match_indices(concat!("data-", "copy ")))
            {
                found += 1;
                // The markup, not the prose. The first version of
                // this looked for the word and a doc comment
                // explaining the rule satisfied it — so breaking the
                // page on purpose left the guard green, which is how
                // it was caught.
                let before = &source[index.saturating_sub(400)..index];
                if !before.contains(r#"class="dsn-line""#) {
                    loose.push(format!("{name} @ {index}"));
                }
            }
        }
        assert!(
            found > 2,
            "the scan found {found} copyable blocks, so it is reading the wrong place"
        );
        assert!(
            loose.is_empty(),
            "these get a full-width button under them instead of beside them: {loose:#?}"
        );
    }

    /// Every stylesheet the console paints with, as a browser receives it.
    fn painted() -> String {
        format!(
            "{}\n{}",
            include_str!("../../../assets/wabot.css"),
            super::CSS
        )
    }

    fn uncommented(sheet: &str) -> String {
        let mut plain = String::new();
        let mut rest = sheet;
        while let Some(start) = rest.find("/*") {
            plain.push_str(&rest[..start]);
            rest = rest[start..]
                .find("*/")
                .map_or("", |end| &rest[start + end + 2..]);
        }
        plain.push_str(rest);
        plain
    }

    /// The `background` shorthand clears the image, and a select's arrow is
    /// one. **Shipped otherwise**: `.card select` set it, so every select
    /// on a card — which is every select — read as a text field.
    #[test]
    fn a_select_keeps_its_arrow() {
        let mut reached = 0;
        let mut cleared = Vec::new();
        for rule in uncommented(&painted()).split('}') {
            let Some((opening, body)) = rule.rsplit_once('{') else {
                continue;
            };
            let selector = opening.rsplit('{').next().unwrap_or_default().trim();
            let of_a_select = selector.split(',').any(|one| {
                let last = one.split_whitespace().last().unwrap_or_default();
                last.split([':', '.', '[']).next() == Some("select")
            });
            if !of_a_select {
                continue;
            }
            reached += 1;
            let shorthand = body
                .split(';')
                .filter_map(|declaration| declaration.split_once(':'))
                .any(|(property, _)| property.trim() == "background");
            if shorthand {
                cleared.push(selector.to_string());
            }
        }
        assert!(reached > 4, "the stylesheets were not read: {reached}");
        assert!(cleared.is_empty(), "these clear it: {cleared:#?}");
    }

    /// The rules at the top level whose selector is one class and nothing
    /// else, as (class, its declarations' property names).
    fn bare_rules(sheet: &str) -> Vec<(String, Vec<String>)> {
        let plain = uncommented(sheet);
        let mut rules = Vec::new();
        let mut depth = 0usize;
        let mut selector = String::new();
        let mut body = String::new();
        for c in plain.chars() {
            match c {
                '{' => {
                    depth += 1;
                    if depth == 1 {
                        body.clear();
                    }
                }
                '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        let name = selector.trim();
                        let bare = name.strip_prefix('.').is_some_and(|class| {
                            !class.is_empty()
                                && class
                                    .chars()
                                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                        });
                        if bare {
                            let properties = body
                                .split(';')
                                .filter_map(|declaration| declaration.split_once(':'))
                                .map(|(property, _)| property.trim().to_string())
                                .filter(|property| !property.is_empty())
                                .collect();
                            rules.push((name.to_string(), properties));
                        }
                        selector.clear();
                    }
                }
                _ if depth == 0 => selector.push(c),
                _ if depth == 1 => body.push(c),
                _ => {}
            }
        }
        rules
    }

    /// **A class name already taken is not caught by anything else.**
    /// v0.46.1 gave the passkeys' small square `.tile`, which was already
    /// the card of Projects, Organisations and Nodes; the later rule's
    /// `display` and `width` won, and those pages' cards collapsed into
    /// two-rem squares with their text spilling out. Every test passed,
    /// and Jorge found it on a real node.
    ///
    /// Two rules for one class are fine when they say different things —
    /// `.app-shell` has three, its canvas, its chart colours and its
    /// height. One property set twice is the later rule silently undoing
    /// the earlier one, which is what a reused name does.
    #[test]
    fn no_class_has_a_property_set_by_two_of_its_rules() {
        let rules = bare_rules(&painted());
        assert!(
            rules.iter().any(|(class, _)| class == ".app-shell"),
            "the stylesheets were not read: {} bare rules",
            rules.len()
        );
        let mut seen: Vec<(&str, &str)> = Vec::new();
        let mut twice = Vec::new();
        for (class, properties) in &rules {
            for property in properties {
                let pair = (class.as_str(), property.as_str());
                if seen.contains(&pair) {
                    twice.push(format!("{class} {{ {property} }}"));
                } else {
                    seen.push(pair);
                }
            }
        }
        assert!(
            twice.is_empty(),
            "set by two rules of the same class, so one undoes the other: {twice:#?}"
        );
    }

    /// A long value wrapped into what read as several variables, and
    /// nobody could tell where the next name began (Jorge, 2026-12-31).
    /// Read off the features rather than off the four fields there are
    /// today, so the fifth cannot be written without it.
    #[test]
    fn every_field_of_variables_keeps_a_long_line_whole() {
        let opening = format!("<{}", "textarea");
        let fields: Vec<String> = crate::tree::rust_files(&["src/features"])
            .iter()
            .flat_map(|path| {
                std::fs::read_to_string(path)
                    .expect("a source file")
                    .lines()
                    .filter(|line| line.contains(&opening) && line.contains("name=\"env\""))
                    .map(|line| format!("{}: {}", path.display(), line.trim()))
                    .collect::<Vec<_>>()
            })
            .collect();
        assert!(fields.len() >= 4, "the fields were not found: {fields:#?}");
        let wrapping: Vec<&String> = fields
            .iter()
            .filter(|field| !field.contains("whole-lines"))
            .collect();
        assert!(
            wrapping.is_empty(),
            "these wrap a long value: {wrapping:#?}"
        );
        let sheet = uncommented(&painted());
        let rule = sheet
            .split(".whole-lines {")
            .nth(1)
            .and_then(|rest| rest.split('}').next())
            .expect("the rule");
        assert!(rule.contains("white-space: pre;"), "{rule}");
        assert!(rule.contains("overflow-x: auto;"), "{rule}");
    }
}
