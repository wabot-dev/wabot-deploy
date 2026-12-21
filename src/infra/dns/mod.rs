//! The zones this node answers DNS for, built from the rows and held where
//! the listener reads them.
//!
//! Replaced whole on every change, like the route table: a query is answered
//! from what is in memory, and a lock on that would put every answer behind
//! the rare write.

pub mod delegation;
pub mod dispatch;
pub mod names;
pub mod server;

use std::collections::BTreeMap;
use std::sync::Arc;

use arc_swap::ArcSwap;
use hickory_server::net::runtime::TokioRuntimeProvider;
use hickory_server::proto::rr::rdata::{self, caa::KeyValue};
use hickory_server::proto::rr::{LowerName, Name, RData, Record, RecordType, TSigResponseContext};
use hickory_server::server::{Request, RequestInfo};
use hickory_server::store::in_memory::InMemoryZoneHandler;
use hickory_server::zone_handler::{
    AuthLookup, AxfrPolicy, Catalog, LookupControlFlow, LookupError, LookupOptions, ZoneHandler,
    ZoneTransfer, ZoneType,
};
use tokio::sync::Notify;
use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::dns_record::DnsRecord;
use crate::domain::entities::dns_zone::DnsZone;
use crate::domain::values::record_data::RecordData;
use crate::infra::repositories::zones;

const AUTHORITY_TTL: u32 = 3600;
const REFRESH: i32 = 3600;
const RETRY: i32 = 600;
const EXPIRE: i32 = 1_209_600;

/// One zone as it is served: what the rows say, with the names of the
/// nodes that answer for it already resolved to the names they publish.
#[derive(Debug, Clone)]
pub struct Served {
    pub zone: DnsZone,
    pub records: Vec<DnsRecord>,
    pub name_servers: Vec<String>,
}

pub struct Zones {
    catalog: ArcSwap<Catalog>,
    served: ArcSwap<Vec<Served>>,
    listening: ArcSwap<Vec<server::Listening>>,
    changed: Notify,
}

impl Default for Zones {
    fn default() -> Self {
        Self {
            catalog: ArcSwap::from_pointee(Catalog::new()),
            served: ArcSwap::from_pointee(Vec::new()),
            listening: ArcSwap::from_pointee(Vec::new()),
            changed: Notify::new(),
        }
    }
}

impl Zones {
    /// Where the listener is answering now, and where it could not.
    pub fn listening(&self) -> Arc<Vec<server::Listening>> {
        self.listening.load_full()
    }

    fn set_listening(&self, listening: Vec<server::Listening>) {
        self.listening.store(Arc::new(listening));
    }

    pub fn catalog(&self) -> Arc<Catalog> {
        self.catalog.load_full()
    }

    pub fn served(&self) -> Arc<Vec<Served>> {
        self.served.load_full()
    }

    pub async fn changed(&self) {
        self.changed.notified().await
    }

    /// Read the rows again, answer from them, and tell the listener.
    pub async fn reload(&self, database: &SqliteDatabase) {
        if self.refresh(database).await {
            self.changed.notify_one();
        }
    }

    /// Read the rows again and answer from them, telling nobody — what the
    /// listener itself calls on its timer, which a notice would wake again
    /// at once.
    pub async fn refresh(&self, database: &SqliteDatabase) -> bool {
        let served = match what_this_node_serves(database).await {
            Ok(served) => served,
            Err(error) => {
                tracing::warn!(%error, "could not read the zones; still answering from the last ones");
                return false;
            }
        };
        let mut catalog = Catalog::new();
        for zone in &served {
            match handler(zone) {
                Ok(handler) => {
                    let origin = LowerName::new(&handler.0);
                    catalog.upsert(origin, vec![Arc::new(handler.1) as Arc<dyn ZoneHandler>]);
                }
                Err(reason) => {
                    tracing::warn!(zone = %zone.zone.name, %reason, "a zone this node cannot serve");
                }
            }
        }
        self.catalog.store(Arc::new(catalog));
        self.served.store(Arc::new(served));
        true
    }
}

/// Ask the running node's zone table to read the rows again, wherever the
/// caller is. A process with none registered — every test, and the CLI —
/// has no listener to tell.
pub async fn reload(container: &wabot::prelude::Container, database: &SqliteDatabase) {
    match container.try_resolve::<Zones>() {
        Ok(zones) => zones.reload(database).await,
        Err(_) => tracing::debug!("no zone table here; nothing is answering DNS"),
    }
}

/// The names each node answers as, which is what a zone lists as its name
/// servers: this node's own, and what each other node said — or, for one
/// that never said, its endpoint without the port. A node with none of
/// those has no name to give.
pub async fn published_names(
    database: &SqliteDatabase,
) -> Result<BTreeMap<String, Vec<String>>, String> {
    let nodes = crate::infra::network::all(database)
        .await
        .map_err(|error| error.to_string())?;
    let own = names::of_this_node(database).await;
    let said = names::said_by_others(database)
        .await
        .map_err(|error| error.to_string())?;
    Ok(nodes
        .iter()
        .filter_map(|node| {
            let names = match node.is_self {
                true => own.clone(),
                false => said
                    .get(&node.id)
                    .filter(|names| !names.is_empty())
                    .cloned()
                    .or_else(|| {
                        node.endpoint
                            .as_deref()
                            .map(|endpoint| {
                                endpoint.rsplit_once(':').map_or(endpoint, |(host, _)| host)
                            })
                            .map(|host| vec![host.to_string()])
                    })
                    .unwrap_or_default(),
            };
            (!names.is_empty()).then(|| (node.id.clone(), names))
        })
        .collect())
}

/// What a zone's NS records say: every name of every node that answers for
/// it, in the order the nodes were chosen, each once.
pub async fn name_servers(
    database: &SqliteDatabase,
    servers: &[String],
) -> Result<Vec<String>, String> {
    let published = published_names(database).await?;
    let mut named: Vec<String> = Vec::new();
    for node in answering(database, servers).await? {
        for name in published.get(&node).into_iter().flatten() {
            if !named.contains(name) {
                named.push(name.clone());
            }
        }
    }
    Ok(named)
}

/// Of the nodes chosen for a zone, the ones that answer for it: this node,
/// and the others that still let it use them as a name server. A node that
/// withdrew its grant is not sent the zone, and listing it as a name server
/// anyway would send resolvers to a machine that answers nothing.
pub async fn answering(
    database: &SqliteDatabase,
    servers: &[String],
) -> Result<Vec<String>, String> {
    let agreed: Vec<String> = crate::infra::network::candidates_for(
        database,
        crate::domain::values::capability::Capability::Dns,
    )
    .await
    .map_err(|error| error.to_string())?
    .into_iter()
    .map(|node| node.id)
    .collect();
    let me = crate::infra::network::all(database)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|node| node.is_self)
        .map(|node| node.id);
    Ok(servers
        .iter()
        .filter(|server| Some(*server) == me.as_ref() || agreed.contains(server))
        .cloned()
        .collect())
}

/// The zones this node is answering for now, by id: the ones it serves,
/// and **none while its DNS is off**.
///
/// `what_this_node_serves` is what the listener would load, and three
/// pages read "answered" straight off it. So a zone's row said Answered on
/// a node that listened on no port, beside a page of the same zone saying
/// nobody answered for it yet. Met on the VM on 2026-12-21, when an agent
/// was told the same thing.
pub async fn answered_here(database: &SqliteDatabase) -> Result<Vec<String>, String> {
    use crate::domain::values::capability::Capability;
    if !crate::infra::network::capability::provides(database, Capability::Dns).await {
        return Ok(Vec::new());
    }
    Ok(what_this_node_serves(database)
        .await?
        .into_iter()
        .map(|served| served.zone.id)
        .collect())
}

/// The zones whose servers include this node, and the ones it was sent.
pub async fn what_this_node_serves(database: &SqliteDatabase) -> Result<Vec<Served>, String> {
    let me = crate::infra::network::all(database)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|node| node.is_self)
        .map(|node| node.id);

    let mut served = Vec::new();
    for zone in zones::all(database)
        .await
        .map_err(|error| error.to_string())?
    {
        let servers = zones::servers(database, &zone.id)
            .await
            .map_err(|error| error.to_string())?;
        let answers_here = match &zone.authority_id {
            None => me.as_ref().is_some_and(|me| servers.contains(me)),
            Some(authority) => crate::infra::network::capability::granted_to(database, authority)
                .await
                .contains(&crate::domain::values::capability::Capability::Dns),
        };
        if !answers_here {
            continue;
        }
        let records = zones::records(database, &zone)
            .await
            .map_err(|error| error.to_string())?;
        let name_servers = match zone.is_ours() {
            true => name_servers(database, &servers).await?,
            false => zone.received_name_servers.clone(),
        };
        served.push(Served {
            zone,
            records,
            name_servers,
        });
    }
    Ok(served)
}

fn handler(served: &Served) -> Result<(Name, Zone), String> {
    let origin = absolute(served.zone.name.as_str())?;
    let serial = served.zone.serial;
    let mut handler = InMemoryZoneHandler::<TokioRuntimeProvider>::empty(
        origin.clone(),
        ZoneType::Primary,
        AxfrPolicy::Deny,
    );

    let primary = match served.name_servers.first() {
        Some(name) => absolute(name)?,
        None => origin.clone(),
    };
    let soa = rdata::SOA::new(
        primary,
        absolute(&served.zone.hostmaster())?,
        serial,
        REFRESH,
        RETRY,
        EXPIRE,
        served.zone.default_ttl,
    );
    handler.upsert_mut(
        Record::from_rdata(origin.clone(), AUTHORITY_TTL, RData::SOA(soa)),
        serial,
    );
    for name in &served.name_servers {
        let ns = RData::NS(rdata::NS(absolute(name)?));
        handler.upsert_mut(
            Record::from_rdata(origin.clone(), AUTHORITY_TTL, ns),
            serial,
        );
    }

    let mut wildcards = Vec::new();
    for record in &served.records {
        let owner = absolute(&record.name.fqdn(&served.zone.name))?;
        if owner.is_wildcard() {
            wildcards.push(LowerName::new(&owner.base_name()));
        }
        match rdata_of(&record.data) {
            Ok(data) => {
                handler.upsert_mut(Record::from_rdata(owner, record.ttl, data), serial);
            }
            Err(reason) => tracing::warn!(record = %record.id, %reason, "a record left out"),
        }
    }
    Ok((
        origin,
        Zone {
            records: handler,
            wildcards,
        },
    ))
}

/// hickory's own handler, except that a name a wildcard answers for exists.
///
/// hickory synthesises the A under `*.apps` and then decides whether the
/// name exists by looking only at the names it stores, so the AAAA beside
/// that A came back NXDOMAIN. A resolver that hears NXDOMAIN may forget
/// the name for every type, and musl, asking both at once, refuses it.
struct Zone {
    records: InMemoryZoneHandler<TokioRuntimeProvider>,
    wildcards: Vec<LowerName>,
}

impl Zone {
    fn exists(
        &self,
        name: &LowerName,
        found: LookupControlFlow<AuthLookup>,
    ) -> LookupControlFlow<AuthLookup> {
        let covered = self
            .wildcards
            .iter()
            .any(|parent| parent != name && parent.zone_of(name));
        match found {
            LookupControlFlow::Continue(Err(error)) if error.is_nx_domain() && covered => {
                LookupControlFlow::Continue(Err(LookupError::NameExists))
            }
            found => found,
        }
    }
}

#[async_trait::async_trait]
impl ZoneHandler for Zone {
    fn zone_type(&self) -> ZoneType {
        self.records.zone_type()
    }

    fn axfr_policy(&self) -> AxfrPolicy {
        self.records.axfr_policy()
    }

    fn origin(&self) -> &LowerName {
        self.records.origin()
    }

    async fn lookup(
        &self,
        name: &LowerName,
        rtype: RecordType,
        request_info: Option<&RequestInfo<'_>>,
        lookup_options: LookupOptions,
    ) -> LookupControlFlow<AuthLookup> {
        let found = self
            .records
            .lookup(name, rtype, request_info, lookup_options)
            .await;
        self.exists(name, found)
    }

    async fn search(
        &self,
        request: &Request,
        lookup_options: LookupOptions,
    ) -> (LookupControlFlow<AuthLookup>, Option<TSigResponseContext>) {
        let (found, signed) = self.records.search(request, lookup_options).await;
        match request.request_info() {
            Ok(info) => (self.exists(info.query.name(), found), signed),
            Err(_) => (found, signed),
        }
    }

    async fn nsec_records(
        &self,
        name: &LowerName,
        lookup_options: LookupOptions,
    ) -> LookupControlFlow<AuthLookup> {
        self.records.nsec_records(name, lookup_options).await
    }

    async fn zone_transfer(
        &self,
        request: &Request,
        lookup_options: LookupOptions,
        now: u64,
    ) -> Option<(
        Result<ZoneTransfer, LookupError>,
        Option<TSigResponseContext>,
    )> {
        self.records
            .zone_transfer(request, lookup_options, now)
            .await
    }
}

fn rdata_of(data: &RecordData) -> Result<RData, String> {
    Ok(match data {
        RecordData::A(address) => RData::A(rdata::A(*address)),
        RecordData::Aaaa(address) => RData::AAAA(rdata::AAAA(*address)),
        RecordData::Cname(target) => RData::CNAME(rdata::CNAME(absolute(target)?)),
        RecordData::Mx { priority, exchange } => {
            RData::MX(rdata::MX::new(*priority, absolute(exchange)?))
        }
        RecordData::Txt(text) => RData::TXT(rdata::TXT::new(RecordData::text_strings(text))),
        RecordData::Srv {
            priority,
            weight,
            port,
            target,
        } => RData::SRV(rdata::SRV::new(
            *priority,
            *weight,
            *port,
            absolute(target)?,
        )),
        RecordData::Caa {
            critical,
            tag,
            value,
        } => {
            let mut parts = value.split(';').map(str::trim);
            let issuer = match parts.next().filter(|issuer| !issuer.is_empty()) {
                Some(issuer) => Some(absolute(issuer)?),
                None => None,
            };
            let options: Vec<KeyValue> = parts
                .filter_map(|option| option.split_once('='))
                .map(|(key, value)| KeyValue::new(key.trim(), value.trim()))
                .collect();
            RData::CAA(match tag.as_str() {
                "issuewild" => rdata::CAA::new_issuewild(*critical, issuer, options),
                _ => rdata::CAA::new_issue(*critical, issuer, options),
            })
        }
    })
}

/// Let go of the zones held for nodes this one no longer answers DNS for.
///
/// At boot, beside `network::release_ungranted` and by its rule: the grant
/// is the more recent decision. Until then they are already not answered —
/// `what_this_node_serves` asks the grant every time it is read.
pub async fn forget_ungranted(database: &SqliteDatabase) -> Vec<String> {
    let mut forgotten = Vec::new();
    for zone in zones::all(database).await.unwrap_or_default() {
        let Some(authority) = zone.authority_id.clone() else {
            continue;
        };
        let granted = crate::infra::network::capability::granted_to(database, &authority)
            .await
            .contains(&crate::domain::values::capability::Capability::Dns);
        if !granted && zones::delete(database, &zone).await.is_ok() {
            forgotten.push(zone.name.to_string());
        }
    }
    forgotten
}

/// Ask `at` for a zone's SOA the way a resolver would, and hand back the
/// serial if the answer is authoritative.
///
/// Asking the thing rather than the setting: a switch that is on and a
/// listener that took the port are two different facts, and a firewall in
/// front of either is a third.
pub async fn probe(at: std::net::SocketAddr, zone: &str) -> Result<u32, String> {
    use hickory_server::proto::op::ResponseCode;
    use hickory_server::proto::rr::RecordType;

    let answer = ask(at, zone, RecordType::SOA).await?;
    if answer.metadata.response_code != ResponseCode::NoError {
        return Err(format!("answered {}", answer.metadata.response_code));
    }
    if !answer.metadata.authoritative {
        return Err("answered, but not as the authority for it".into());
    }
    answer
        .answers
        .iter()
        .find_map(|record| match &record.data {
            RData::SOA(soa) => Some(soa.serial),
            _ => None,
        })
        .ok_or_else(|| "answered without the zone's SOA".to_string())
}

pub async fn holds_text(at: std::net::SocketAddr, name: &str, value: &str) -> Result<bool, String> {
    use hickory_server::proto::op::ResponseCode;
    use hickory_server::proto::rr::RecordType;

    let answer = ask(at, name, RecordType::TXT).await?;
    if !answer.metadata.authoritative {
        return Err("answered, but not as the authority for it".into());
    }
    match answer.metadata.response_code {
        ResponseCode::NoError | ResponseCode::NXDomain => {}
        other => return Err(format!("answered {other}")),
    }
    Ok(answer.answers.iter().any(|record| match &record.data {
        RData::TXT(txt) => {
            txt.txt_data
                .iter()
                .map(|part| String::from_utf8_lossy(part))
                .collect::<String>()
                == value
        }
        _ => false,
    }))
}

async fn ask(
    at: std::net::SocketAddr,
    name: &str,
    kind: hickory_server::proto::rr::RecordType,
) -> Result<hickory_server::proto::op::Message, String> {
    use hickory_server::proto::op::{Message, Query};

    let mut question = Message::query();
    question.add_query(Query::query(absolute(name)?, kind));
    let asked = question.to_vec().map_err(|error| error.to_string())?;

    let local: std::net::SocketAddr = match at {
        std::net::SocketAddr::V4(_) => "0.0.0.0:0".parse().map_err(|_| "no local address")?,
        std::net::SocketAddr::V6(_) => "[::]:0".parse().map_err(|_| "no local address")?,
    };
    let socket = tokio::net::UdpSocket::bind(local)
        .await
        .map_err(|error| error.to_string())?;
    socket
        .send_to(&asked, at)
        .await
        .map_err(|error| error.to_string())?;
    let mut buffer = vec![0u8; 4096];
    let read = tokio::time::timeout(std::time::Duration::from_secs(2), socket.recv(&mut buffer))
        .await
        .map_err(|_| "no answer within two seconds".to_string())?
        .map_err(|error| error.to_string())?;
    Message::from_vec(&buffer[..read]).map_err(|error| error.to_string())
}

fn absolute(name: &str) -> Result<Name, String> {
    let name = name.trim_end_matches('.');
    Name::from_ascii(format!("{name}.")).map_err(|error| format!("{name}: {error}"))
}
