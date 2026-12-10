//! What a copy of a plain service is started from: the instruction, on
//! every node.
//!
//! A copy here used to be built from the owner's rows and a copy elsewhere
//! from the rows an errand wrote, so a setting the errand did not carry
//! worked on one node and silently not on the other. Ceilings, the release,
//! the ports, the volumes and the log's timestamps each went that way
//! (`docs/network.md`, phase 14). Both are built from the instruction now,
//! the owner's from the one it builds for itself.

use sha2::{Digest, Sha256};

use crate::domain::entities::service::Service;
use crate::domain::values::command_line::CommandLine;
use crate::infra::network::errand;

/// What a container was started from, written on it.
pub const LABEL: &str = "wabot.instruction";

/// What an instruction says that starts no container: which copies, and
/// whether; how it is pulled; and two reservations the node only counts.
/// Everything else is taken to matter, so a field added later replaces a
/// copy when it changes rather than being forgotten here.
const STARTS_NOTHING: &[&str] = &[
    "slots",
    "running",
    "username",
    "secret",
    "log_budget",
    "disk_limit",
];

/// One line saying what a copy was started from.
///
/// From the instruction as this version reads it, not as it arrived: a
/// node that has just been updated then finds that a copy started before
/// the update was started from less than it now understands, and replaces
/// it. Keys are written in order, so the line does not depend on how a
/// version happens to lay the struct out.
pub fn digest(said: &errand::Host) -> String {
    let mut value = serde_json::to_value(said).unwrap_or_default();
    if let Some(fields) = value.as_object_mut() {
        for name in STARTS_NOTHING {
            fields.remove(*name);
        }
    }
    let mut line = String::new();
    canonical(&value, &mut line);
    format!("{:x}", Sha256::digest(line.as_bytes()))
}

fn canonical(value: &serde_json::Value, line: &mut String) {
    match value {
        serde_json::Value::Object(fields) => {
            let mut names: Vec<&String> = fields.keys().collect();
            names.sort();
            line.push('{');
            for name in names {
                line.push_str(&serde_json::Value::String(name.clone()).to_string());
                line.push(':');
                canonical(&fields[name], line);
                line.push(',');
            }
            line.push('}');
        }
        serde_json::Value::Array(items) => {
            line.push('[');
            for item in items {
                canonical(item, line);
                line.push(',');
            }
            line.push(']');
        }
        other => line.push_str(&other.to_string()),
    }
}

/// What a running container was started from, against what is said now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Started {
    /// Before containers were labelled. Left as it is by a boot, so the
    /// release that brought the label recreates nothing at its first
    /// start, and replaced by a deployment, as every deployment used to.
    Unlabelled,
    AsSaid,
    Otherwise,
}

pub fn started(
    labels: &std::collections::BTreeMap<String, String>,
    said: &errand::Host,
) -> Started {
    match labels.get(LABEL) {
        None => Started::Unlabelled,
        Some(from) if from == &digest(said) => Started::AsSaid,
        Some(_) => Started::Otherwise,
    }
}

/// The service as its instruction describes it: who it is from its row,
/// and everything a copy is started with from what was said.
///
/// **Every field is written out, with no `..row`.** A field added to
/// `Service` does not compile here until somebody says which of the two it
/// is, and one a copy is started with has to be on the instruction to be
/// said — which is what makes it travel.
pub fn instructed(row: &Service, said: &errand::Host) -> Service {
    let words =
        |words: &Option<Vec<String>>| words.clone().and_then(|w| CommandLine::from_words(w).ok());
    Service {
        id: row.id.clone(),
        project_id: row.project_id.clone(),
        name: row.name.clone(),
        slug: row.slug.clone(),
        kind: row.kind,
        origin_node_id: row.origin_node_id.clone(),
        desired_state: row.desired_state,
        last_error: row.last_error.clone(),
        address: row.address.clone(),
        track_tag: row.track_tag.clone(),
        auto_deploy: row.auto_deploy,

        image: said.image.clone(),
        env: said.env.clone(),
        memory_limit: said.memory_limit,
        cpu_millicores: said.cpu_millicores,
        disk_limit: said.disk_limit,
        log_timestamps: said.log_timestamps,
        log_budget: said.log_budget,
        entrypoint: words(&said.entrypoint),
        command: words(&said.command),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Written out in full so a field added to the instruction does not
    /// compile until it is here, and `nothing_is_left_at_its_default`
    /// then wants it set.
    fn everything_said() -> errand::Host {
        errand::Host {
            project: "shared".into(),
            service: "web".into(),
            image: "hub.example.com/proj/app@sha256:aaa".into(),
            registry: "hub.example.com".into(),
            username: Some("errand".into()),
            secret: Some("s3cret".into()),
            env: [("A".to_string(), "1".to_string())].into(),
            port: Some(80),
            ports: vec![80, 22],
            slots: vec![1, 2],
            running: true,
            memory_limit: Some(128 << 20),
            cpu_millicores: Some(500),
            disk_limit: Some(1 << 30),
            entrypoint: Some(vec!["/bin/sh".into()]),
            command: Some(vec!["-c".into(), "run".into()]),
            volumes: vec![errand::KeptVolume {
                name: "data".into(),
                path: "/data".into(),
            }],
            log_timestamps: true,
            log_budget: Some(64 << 20),
            afresh_since: Some(1_700_000_000_000),
        }
    }

    fn said_otherwise(name: &str) -> errand::Host {
        let mut value = serde_json::to_value(everything_said()).expect("plain data");
        let field = value.get_mut(name).expect("a field of the instruction");
        *field = match field.take() {
            serde_json::Value::Bool(on) => (!on).into(),
            serde_json::Value::Number(number) => (number.as_u64().expect("unsigned") + 1).into(),
            serde_json::Value::String(text) => format!("{text}x").into(),
            serde_json::Value::Array(mut items) => {
                items.push(items[0].clone());
                items.into()
            }
            serde_json::Value::Object(mut fields) => {
                fields.insert("ANOTHER".into(), "1".into());
                fields.into()
            }
            serde_json::Value::Null => unreachable!("see `nothing_is_left_at_its_default`"),
        };
        serde_json::from_value(value).expect("still an instruction")
    }

    fn fields() -> Vec<String> {
        serde_json::to_value(everything_said())
            .expect("plain data")
            .as_object()
            .expect("an object")
            .keys()
            .cloned()
            .collect()
    }

    /// A field that is skipped when it says nothing is missing from what
    /// is written, and the test below would then never try it. The count
    /// is of the fields in `everything_said`, which the compiler keeps
    /// whole.
    #[test]
    fn nothing_is_left_at_its_default() {
        let value = serde_json::to_value(everything_said()).expect("plain data");
        let written = value.as_object().expect("an object");
        assert_eq!(written.len(), 20, "{:?}", written.keys());
        assert!(written.values().all(|said| !said.is_null()));
    }

    /// Read off the instruction rather than off a list of names: a field
    /// that starts a container and was forgotten would leave a copy
    /// running what its owner changed.
    #[test]
    fn whatever_else_is_said_replaces_the_copy_when_it_changes() {
        let started_from = digest(&everything_said());
        for name in fields() {
            let changed = digest(&said_otherwise(&name)) != started_from;
            assert_eq!(changed, !STARTS_NOTHING.contains(&name.as_str()), "{name}");
        }
    }

    /// The decision a deployment and a boot each make about a copy that
    /// is running, on values: a test cannot ask containerd.
    #[test]
    fn a_copy_is_known_by_what_it_was_started_from() {
        let said = everything_said();
        let labelled = |from: String| [(LABEL.to_string(), from)].into();

        assert_eq!(started(&Default::default(), &said), Started::Unlabelled);
        assert_eq!(started(&labelled(digest(&said)), &said), Started::AsSaid);
        assert_eq!(
            started(&labelled(digest(&said)), &said_otherwise("afresh_since")),
            Started::Otherwise,
            "asked to start again"
        );
        assert_eq!(
            started(&labelled(digest(&said)), &said_otherwise("slots")),
            Started::AsSaid,
            "another copy placed beside it"
        );
    }

    #[test]
    fn a_copy_takes_from_its_row_only_who_it_is() {
        let mut row =
            Service::new("pr-1", "web", "hub.example.com/proj/app:latest", &[]).expect("a service");
        row.memory_limit = Some(1);
        row.log_timestamps = false;
        row.env = [("ROW".to_string(), "1".to_string())].into();

        let wanted = instructed(&row, &everything_said());

        assert_eq!(wanted.id, row.id);
        assert_eq!(wanted.image, "hub.example.com/proj/app@sha256:aaa");
        assert_eq!(wanted.memory_limit, Some(128 << 20));
        assert!(wanted.log_timestamps);
        assert_eq!(wanted.env.get("ROW"), None);
        assert_eq!(wanted.env.get("A").map(String::as_str), Some("1"));
    }
}
