use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::policies::stability::{Reason, Row, State, Stop};
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::time_zone::TimeZone;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::see_stability_request::SeeStabilityRequest;
use crate::features::agents::service_named_request::ServiceNamedRequest;
use crate::features::agents::stability_described_response::{
    DayJudged, Judged, StabilityDescribedResponse,
};
use crate::features::stability::describe_service_stability_command::DescribeServiceStability;
use crate::infra::node::memory::human;

const WEEK: u32 = 7;
const PERIOD: u32 = 30;

fn clock(at_ms: i64) -> String {
    match time::OffsetDateTime::from_unix_timestamp(at_ms / 1000) {
        Ok(at) => format!("{:02}:{:02}", at.hour(), at.minute()),
        Err(_) => String::new(),
    }
}

fn day(at_ms: i64) -> String {
    match time::OffsetDateTime::from_unix_timestamp(at_ms / 1000) {
        Ok(at) => format!(
            "{:04}-{:02}-{:02}",
            at.year(),
            u8::from(at.month()),
            at.day()
        ),
        Err(_) => String::new(),
    }
}

fn whose(slot: Option<u32>) -> String {
    slot.map(|slot| format!("copy #{slot} "))
        .unwrap_or_default()
}

fn stops(stops: &[Stop]) -> String {
    stops
        .iter()
        .map(|stop| {
            let what = match (stop.oom, stop.code) {
                (true, _) => "killed for memory".to_string(),
                (false, Some(code)) => format!("exited with {code}"),
                (false, None) => "stopped".to_string(),
            };
            format!("{}{what} at {}", whose(stop.slot), clock(stop.at))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn why(reason: &Reason) -> String {
    match reason {
        Reason::NoData => "nothing was measured".to_string(),
        Reason::Available { percent } => format!("available {percent:.2} % of the day"),
        Reason::Down { slot, minutes } => {
            format!("{}not running for {minutes} min", whose(*slot))
        }
        Reason::Unmeasured { slot, minutes } => {
            format!("{}not measured for {minutes} min", whose(*slot))
        }
        Reason::Stopped { stops: list } | Reason::OomKilled { stops: list } => stops(list),
        Reason::MemoryPeak { bytes, percent } => match percent {
            Some(percent) => format!("peaked at {}, {percent} % of its ceiling", human(*bytes)),
            None => format!("peaked at {}", human(*bytes)),
        },
        Reason::Throttled { minutes } => format!("{minutes} min at its CPU ceiling"),
        Reason::CpuPeak { millicores } => format!("peaked at {millicores}m"),
        Reason::Traffic { ratio } => format!("{ratio:.1} times its usual traffic"),
        Reason::TrafficPeak { bytes_per_second } => {
            format!("peaked at {}/s", human(*bytes_per_second))
        }
        Reason::Disk {
            bytes,
            percent,
            full_in_days,
        } => {
            let mut said = format!("holds {}", human(*bytes));
            if let Some(percent) = percent {
                said.push_str(&format!(", {percent} % of its ceiling"));
            }
            if let Some(days) = full_in_days {
                said.push_str(&format!(
                    ", full in about {} days at this rate",
                    (*days).max(1)
                ));
            }
            said
        }
        Reason::BackedUp { at, detail } => match detail {
            Some(detail) => format!("backed up at {}: {detail}", clock(*at)),
            None => format!("backed up at {}", clock(*at)),
        },
        Reason::BackupRetried { failed_at, done_at } => format!(
            "a backup failed at {} and one was done at {}",
            clock(*failed_at),
            clock(*done_at)
        ),
        Reason::BackupMissing { failed, last_ok } => {
            let mut said = match failed {
                Some((at, Some(reason))) => format!("a backup failed at {}: {reason}", clock(*at)),
                Some((at, None)) => format!("a backup failed at {}", clock(*at)),
                None => "no backup was taken".to_string(),
            };
            if let Some(at) = last_ok {
                said.push_str(&format!(
                    "; the last good one is of {} {}",
                    day(*at),
                    clock(*at)
                ));
            }
            said
        }
        Reason::BackupNotDue { last_ok } => format!(
            "none was due; the last one is of {} {}",
            day(*last_ok),
            clock(*last_ok)
        ),
        Reason::BackupsOff => "backups are off on this node".to_string(),
        Reason::Following => "its standbys followed the primary".to_string(),
        Reason::Unfollowed { minutes } => {
            format!("a standby did not follow for {minutes} min")
        }
    }
}

fn row(row: Row) -> &'static str {
    match row {
        Row::Availability => "availability",
        Row::Memory => "memory",
        Row::Cpu => "cpu",
        Row::Network => "network",
        Row::Disk => "disk",
        Row::Backups => "backups",
        Row::Replicas => "replicas",
    }
}

fn state(state: State) -> &'static str {
    match state {
        State::Good => "good",
        State::Attention => "attention",
        State::Incident => "incident",
        State::NoData => "no data",
    }
}

/// The judgement the Stability tab draws, read by the same command, in
/// UTC: an agent has no time zone of its own to read a day in.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &SeeStabilityRequest,
) -> Result<StabilityDescribedResponse, String> {
    let named = ServiceNamedRequest {
        project: asked.project.clone(),
        service: asked.service.clone(),
    };
    let (project, service) =
        agent_finds_a_service::run(database, agent, &named, AgentLevel::Queries).await?;
    let seen = DescribeServiceStability {
        project: &project,
        service: &service,
        days: PERIOD,
        day: None,
        event: None,
        zone: &TimeZone::utc(),
    }
    .run(database)
    .await?;
    let wanted = asked.days.unwrap_or(WEEK).min(PERIOD) as usize;
    let skipped = seen.strip.len().saturating_sub(wanted);
    Ok(StabilityDescribedResponse {
        note: crate::features::agents::agent_list_services::PRINTED,
        project: project.slug,
        service: service.slug,
        days: seen
            .strip
            .iter()
            .skip(skipped)
            .map(|judged| DayJudged {
                day: day(judged.start),
                judged: judged
                    .verdicts
                    .iter()
                    .map(|(what, verdict)| Judged {
                        what: row(*what),
                        state: state(verdict.state),
                        why: why(&verdict.reason),
                    })
                    .collect(),
                deploys: judged.stats.deploys,
                crashes: judged.stats.crashes,
                oom_kills: judged.stats.oom_kills,
                minutes_at_cpu_ceiling: judged.stats.throttled_minutes,
                minutes_unmeasured: judged.stats.missing_minutes,
                backups_failed: judged.stats.backups_failed,
            })
            .collect(),
        unreachable: seen
            .unreachable
            .into_iter()
            .map(|(node, reason)| format!("{node}: {reason}"))
            .collect(),
    })
}
