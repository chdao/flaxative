//! [`AllowedOrigins`]: where an account's token may go (multi-instance spec §11, plan
//! Task 18).
//!
//! A link sends its account's token only to its instance and to the origins of the endpoints
//! its instance's discovery document names. Every comparison is by origin (scheme, host and
//! port, `url::Url::origin`), never by host alone: two instances on one host with other ports
//! are two instances, and so are `127.0.0.1` and `localhost` on one port.

use fluxer_proto::{Endpoints, WellKnown};
use url::{Origin, Url};

/// A set of origins (tuple origins only: an opaque origin, such as a `data:` URL's, is never
/// equal to anything and is never kept).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AllowedOrigins(Vec<Origin>);

impl AllowedOrigins {
    /// The origins of every endpoint of `well_known` that is a URL.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "the link follows the endpoints its store keeps")
    )]
    pub(crate) fn of_endpoints(well_known: &WellKnown) -> AllowedOrigins {
        Self::of(&well_known.endpoints)
    }

    /// The origins of every endpoint of `endpoints` that is a URL (what a store keeps of its
    /// instance's discovery document).
    pub(crate) fn of(endpoints: &Endpoints) -> AllowedOrigins {
        let Endpoints {
            api,
            api_client,
            api_public,
            gateway,
            media,
            static_cdn,
            webapp,
            upload_relay,
            invite,
            // Web pages, not services the client calls: the token never goes there.
            marketing: _,
            gift: _,
        } = endpoints;
        let mut origins = AllowedOrigins::default();
        for endpoint in [
            Some(api),
            Some(api_client),
            Some(api_public),
            Some(gateway),
            Some(media),
            Some(static_cdn),
            Some(webapp),
            upload_relay.as_ref(),
            invite.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            if let Ok(url) = Url::parse(endpoint) {
                origins.add(&url);
            }
        }
        origins
    }

    /// The origins of `urls`.
    pub(crate) fn of_urls<'a>(urls: impl IntoIterator<Item = &'a Url>) -> AllowedOrigins {
        let mut origins = AllowedOrigins::default();
        for url in urls {
            origins.add(url);
        }
        origins
    }

    /// Adds `url`'s origin.
    pub(crate) fn add(&mut self, url: &Url) {
        let origin = url.origin();
        if origin.is_tuple() && !self.0.contains(&origin) {
            self.0.push(origin);
        }
    }

    /// Whether `url` is on one of the origins.
    pub(crate) fn allows(&self, url: &Url) -> bool {
        let origin = url.origin();
        origin.is_tuple() && self.0.contains(&origin)
    }

    /// Every origin of every set, once.
    pub(crate) fn union(sets: impl IntoIterator<Item = AllowedOrigins>) -> AllowedOrigins {
        let mut all = AllowedOrigins::default();
        for origin in sets.into_iter().flat_map(|set| set.0) {
            if !all.0.contains(&origin) {
                all.0.push(origin);
            }
        }
        all
    }

    /// Each origin as a URL (`scheme://host:port/`).
    pub(crate) fn urls(&self) -> Vec<Url> {
        self.0
            .iter()
            .filter_map(|origin| Url::parse(&origin.ascii_serialization()).ok())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).expect("a URL")
    }

    fn well_known(base: &str, ws: &str) -> WellKnown {
        serde_json::from_value(serde_json::json!({
            "api_code_version": 1,
            "endpoints": {
                "api": format!("{base}api"),
                "api_client": format!("{base}api"),
                "api_public": format!("{base}api"),
                "gateway": format!("{ws}gateway"),
                "media": format!("{base}media"),
                "static_cdn": format!("{base}static"),
                "webapp": base,
                "invite": format!("{base}invite"),
            },
        }))
        .expect("a discovery document")
    }

    #[test]
    fn endpoints_are_allowed_by_origin() {
        let origins = AllowedOrigins::of_endpoints(&well_known(
            "http://127.0.0.1:4000/",
            "ws://127.0.0.1:4000/",
        ));
        assert!(origins.allows(&url("http://127.0.0.1:4000/api/v1/users/@me")));
        assert!(origins.allows(&url("ws://127.0.0.1:4000/gateway?v=1")));
        // Another port, another host for the same address, another scheme: other origins.
        assert!(!origins.allows(&url("http://127.0.0.1:4001/api/v1/users/@me")));
        assert!(!origins.allows(&url("http://localhost:4000/api/v1/users/@me")));
        assert!(!origins.allows(&url("https://127.0.0.1:4000/api/v1/users/@me")));
        assert!(!origins.allows(&url("data:text/plain,x")));
        assert!(!AllowedOrigins::default().allows(&url("http://127.0.0.1:4000/")));
    }

    #[test]
    fn a_malformed_endpoint_is_left_out() {
        let mut document = well_known("http://127.0.0.1:4000/", "ws://127.0.0.1:4000/");
        document.endpoints.gateway = "not a URL".to_owned();
        let origins = AllowedOrigins::of_endpoints(&document);
        assert!(origins.allows(&url("http://127.0.0.1:4000/")));
        assert!(!origins.allows(&url("ws://127.0.0.1:4000/gateway")));
    }

    #[test]
    fn union_holds_each_origin_once() {
        let first = AllowedOrigins::of_urls([&url("http://127.0.0.1:4000/media")]);
        let second = AllowedOrigins::of_urls([
            &url("http://127.0.0.1:4000/static"),
            &url("http://localhost:4001/media"),
        ]);
        let all = AllowedOrigins::union([first, second]);
        assert_eq!(
            all.urls(),
            vec![url("http://127.0.0.1:4000/"), url("http://localhost:4001/")]
        );
    }

    /// Review Focus 2 of the plan: world 1's origins do not take world 2's port on world 1's
    /// host. Here, not in `tests/multi_account_runtime.rs`: the type is the crate's own.
    #[cfg(feature = "devserver")]
    #[tokio::test(flavor = "multi_thread")]
    async fn same_host_other_port_is_another_origin() {
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        let worlds = fluxer_devserver::DevWorlds::spawn(&fixtures, "multi");
        let discovery = |world: &Url| {
            let client = fluxer_api::ApiClient::new(world.clone(), uuid::Uuid::nil());
            async move { client.discover().await.expect("the discovery document") }
        };
        let first = AllowedOrigins::of_endpoints(&discovery(&worlds.first.instance_url).await);
        let second = AllowedOrigins::of_endpoints(&discovery(&worlds.second.instance_url).await);
        let second_port = worlds.second.instance_url.port().expect("a port");
        assert!(first.allows(&worlds.first.instance_url));
        assert!(!first.allows(&worlds.second.instance_url));
        assert!(!first.allows(&url(&format!("http://127.0.0.1:{second_port}/"))));
        assert!(!second.allows(&worlds.first.instance_url));
        assert!(second.allows(&worlds.second.instance_url));
    }
}
