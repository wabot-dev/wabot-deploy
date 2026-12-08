use hypertext::prelude::*;

use crate::domain::values::record_data::RecordKind;
use crate::features::dns::texts::{t, word};
use crate::shell::layouts::layout;

pub struct NewRecordPage<'a> {
    pub zone: &'a str,
    pub action: &'a str,
    pub back: &'a str,
    pub error: Option<&'a str>,
}

fn example(kind: RecordKind) -> &'static str {
    match kind {
        RecordKind::A => "203.0.113.7",
        RecordKind::Aaaa => "2001:db8::7",
        RecordKind::Cname => "www.example.com",
        RecordKind::Mx => "mail.example.com",
        RecordKind::Txt => "v=spf1 -all",
        RecordKind::Srv => "5 5060 sip.example.com",
        RecordKind::Caa => "issue letsencrypt.org",
    }
}

pub fn render<'a>(page: &'a NewRecordPage<'a>) -> impl Renderable + 'a {
    rsx! {
        <div class="stack-sm">
            <h1>(t("Add record"))</h1>
            <p class="tile-detail"><code>(page.zone)</code></p>
        </div>
        @if let Some(message) = page.error {
            (layout::error_note(word(message)))
        }
        (wabot::ui::hypertext::island_bare("fields", rsx! {
        <form method="post" action=(page.action) class="card stack">
            <label for="record-kind">(t("Type"))</label>
            <select id="record-kind" name="kind">
                @for kind in RecordKind::ALL {
                    <option value=(kind.name())>(kind.name())</option>
                }
            </select>

            <label for="record-name">(t("Name"))</label>
            <input id="record-name" name="name" type="text" autocomplete="off" placeholder="@" autofocus>
            <p class="field-hint">(t("@ is the domain itself."))</p>

            <label for="record-value">(t("Value"))</label>
            <input id="record-value" name="value" type="text" autocomplete="off" required>
            @for kind in RecordKind::ALL {
                <p class="field-hint" data-when=(format!("kind={}", kind.name()))>
                    (t("Like "))<code>(example(kind))</code>
                </p>
            }

            <div class="stack" data-when="kind=MX|SRV">
                <label for="record-priority">(t("Priority"))</label>
                <input id="record-priority" name="priority" type="text" inputmode="numeric"
                       autocomplete="off" data-required-when="kind=MX|SRV">
                <p class="field-hint">(t("Lower is tried first."))</p>
            </div>

            <label for="record-ttl">(t("TTL"))</label>
            <input id="record-ttl" name="ttl" type="text" inputmode="numeric" autocomplete="off" placeholder="300">
            <p class="field-hint">(t("Seconds."))</p>

            <div class="actions">
                <button type="submit">(t("Add record"))</button>
                <a class="btn btn-ghost" href=(page.back)>(t("Cancel"))</a>
            </div>
        </form>
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::values::record_data::RecordData;

    #[test]
    fn every_example_is_one_the_form_takes() {
        for kind in RecordKind::ALL {
            assert!(
                RecordData::parse(kind, example(kind), Some("10")).is_ok(),
                "{} refuses its own example",
                kind.name()
            );
        }
    }

    #[test]
    fn a_priority_is_asked_of_the_kinds_that_have_one() {
        let html = render(&NewRecordPage {
            zone: "example.com",
            action: "/add",
            back: "/back",
            error: None,
        })
        .render()
        .into_inner();
        crate::web::console::tests::conditions_name_real_controls(&html);
        let with: Vec<&str> = RecordKind::ALL
            .into_iter()
            .filter(|kind| RecordData::parse(*kind, example(*kind), None).is_err())
            .map(|kind| kind.name())
            .collect();
        assert!(
            html.contains(&format!(r#"data-when="kind={}""#, with.join("|"))),
            "{with:?} need one: {html}"
        );
    }
}
