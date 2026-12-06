//! Two instances at once (multi-instance plan, Task 2; spec §12): a [`DevWorlds`] is two
//! [`DevServer`]s, the first on `127.0.0.1` and the second on `localhost`, each on its own
//! port with its own discovery document, users and tokens. They share one token registry, so
//! each [`RequestLog`](crate::RequestLog) can tell a token of the other world.

use std::path::Path;

use crate::personas::TokenRegistry;
use crate::scenario::Scenario;
use crate::{DevServer, Error, WorldHost};

/// Two running worlds. Dropping it stops both.
#[derive(Debug)]
pub struct DevWorlds {
    /// The scenario's own world, on `127.0.0.1`.
    pub first: DevServer,
    /// The scenario's `[worlds] second`, on `localhost`.
    pub second: DevServer,
}

impl DevWorlds {
    /// Starts `scenario` (`<fixtures_dir>/scenarios/<scenario>.toml`) on `127.0.0.1` and the
    /// scenario its `[worlds] second` names on `localhost`. Must be called inside a tokio
    /// runtime. Scripts are played through each world's own server
    /// (`worlds.second.chat_script()`).
    ///
    /// # Panics
    ///
    /// As [`DevServer::spawn`], and when the scenario has no `[worlds] second`. Use
    /// [`DevWorlds::try_spawn`] to handle the error instead.
    #[must_use]
    pub fn spawn(fixtures_dir: &Path, scenario: &str) -> DevWorlds {
        match Self::try_spawn(fixtures_dir, scenario) {
            Ok(worlds) => worlds,
            Err(error) => panic!("fluxer-devserver could not start two worlds: {error}"),
        }
    }

    /// [`DevWorlds::spawn`], reporting failures instead of panicking.
    pub fn try_spawn(fixtures_dir: &Path, scenario: &str) -> Result<DevWorlds, Error> {
        let (config, path) = Scenario::read(fixtures_dir, scenario)?;
        let Some(worlds) = config.worlds else {
            return Err(Error::Fixture {
                path,
                reason: "no `[worlds] second`: the scenario has one world".to_owned(),
            });
        };
        Self::spawn_both(fixtures_dir, scenario, &worlds.second, 0)
    }

    /// [`DevWorlds::try_spawn`] with the first world on the loopback `port` (`0`: an
    /// ephemeral one); `Ok(None)`, and nothing started, when the scenario has no
    /// `[worlds] second`. The client's `--devserver` mode starts its scenario this way.
    #[doc(hidden)]
    pub fn try_spawn_on_port(
        fixtures_dir: &Path,
        scenario: &str,
        port: u16,
    ) -> Result<Option<DevWorlds>, Error> {
        let (config, _) = Scenario::read(fixtures_dir, scenario)?;
        let Some(worlds) = config.worlds else {
            return Ok(None);
        };
        Self::spawn_both(fixtures_dir, scenario, &worlds.second, port).map(Some)
    }

    /// `scenario` on `127.0.0.1:<port>` and `second` on `localhost`, sharing their tokens.
    fn spawn_both(
        fixtures_dir: &Path,
        scenario: &str,
        second: &str,
        port: u16,
    ) -> Result<DevWorlds, Error> {
        let tokens = TokenRegistry::default();
        let first = DevServer::try_spawn_at(
            fixtures_dir,
            scenario,
            WorldHost::Loopback,
            tokens.clone(),
            port,
        )?;
        let second = DevServer::try_spawn_with(fixtures_dir, second, WorldHost::Localhost, tokens)?;
        Ok(DevWorlds { first, second })
    }
}
