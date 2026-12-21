use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct PutRecordRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The zone's domain, as list_zones gives it: example.com.")]
    #[min_length(1)]
    pub zone: String,
    #[description("The record's name inside the zone: www, *.apps, or @ for the domain itself. The domain itself when left out.")]
    #[max_length(253)]
    pub name: Option<String>,
    #[description("A, AAAA, CNAME, MX, TXT, SRV or CAA.")]
    #[min_length(1)]
    pub kind: String,
    #[description("What it answers. An address for A and AAAA; a host name for CNAME and MX; the text for TXT; \"weight port host\" for SRV; \"flags tag value\" for CAA, as in: 0 issue letsencrypt.org.")]
    #[min_length(1)]
    #[max_length(4096)]
    pub value: String,
    #[description("The priority, for MX and SRV.")]
    #[max(65535)]
    pub priority: Option<u32>,
    #[description("Seconds a resolver may keep the answer. 300 when left out.")]
    pub ttl: Option<u32>,
}
