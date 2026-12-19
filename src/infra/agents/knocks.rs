//! How many times one address may knock on the agents' door in a window.
//!
//! Registering costs a stranger nothing and leaves a row, starting a
//! request to connect leaves another, and the token endpoint is where a
//! stolen code or refresh token would be tried. In memory, because a
//! restart forgetting the count costs nothing: the rows it protects are
//! bounded by what the store forgets on its own.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Knock {
    /// Registering a client: a row for whoever asks.
    Registering,
    /// Anything else a client or its person's browser does on the way to
    /// a token.
    Calling,
}

impl Knock {
    fn window(self) -> (i64, u32) {
        match self {
            Knock::Registering => (3_600_000, 20),
            Knock::Calling => (60_000, 120),
        }
    }
}

#[derive(Default)]
pub struct Knocks {
    seen: Mutex<HashMap<(IpAddr, Knock), (i64, u32)>>,
}

impl Knocks {
    /// Count one knock and say whether it is still within what an address
    /// is allowed. **The machine itself is never counted**: it is how an
    /// operator's own tools reach it.
    pub fn admits(&self, address: Option<IpAddr>, knock: Knock, now: i64) -> bool {
        let Some(address) = address.filter(|address| !address.is_loopback()) else {
            return true;
        };
        let (window, most) = knock.window();
        let mut seen = self.seen.lock().expect("no panic holds this lock");
        if seen.len() > 10_000 {
            seen.retain(|(_, knock), (since, _)| now - *since < knock.window().0);
        }
        let entry = seen.entry((address, knock)).or_insert((now, 0));
        if now - entry.0 >= window {
            *entry = (now, 0);
        }
        entry.1 += 1;
        entry.1 <= most
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stranger() -> Option<IpAddr> {
        Some("198.51.100.7".parse().expect("an address"))
    }

    #[test]
    fn an_address_registers_twenty_clients_an_hour_and_no_more() {
        let knocks = Knocks::default();
        for _ in 0..20 {
            assert!(knocks.admits(stranger(), Knock::Registering, 1_000));
        }
        assert!(!knocks.admits(stranger(), Knock::Registering, 2_000));
        assert!(
            knocks.admits(
                Some("198.51.100.8".parse().expect("an address")),
                Knock::Registering,
                2_000
            ),
            "another address is counted on its own"
        );
        assert!(
            knocks.admits(stranger(), Knock::Calling, 2_000),
            "and so is asking for a token"
        );
        assert!(knocks.admits(stranger(), Knock::Registering, 1_000 + 3_600_000));
    }

    #[test]
    fn an_address_calls_a_hundred_and_twenty_times_a_minute() {
        let knocks = Knocks::default();
        for _ in 0..120 {
            assert!(knocks.admits(stranger(), Knock::Calling, 0));
        }
        assert!(!knocks.admits(stranger(), Knock::Calling, 59_999));
        assert!(knocks.admits(stranger(), Knock::Calling, 60_000));
    }

    #[test]
    fn the_machine_itself_is_never_counted() {
        let knocks = Knocks::default();
        for address in [None, Some("127.0.0.1".parse().expect("an address"))] {
            for _ in 0..1_000 {
                assert!(knocks.admits(address, Knock::Registering, 0));
            }
        }
    }
}
