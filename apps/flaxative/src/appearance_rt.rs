//! The desktop's colour scheme and reduced-motion preference (#1201, #1227): the binary starts
//! a `flaxative_platform::appearance::AppearanceReader` with the client and hands its channels
//! to the window (`flaxative_ui::Services::{system_scheme, reduced_motion}`); stopping it (or
//! dropping it) at shutdown ends its thread. With `--devserver` the reader is the fake, which
//! reports nothing, so a fixture run reads nothing of the session it runs in; the tests use
//! the fake too. Where the desktop gives nothing, both stay unknown: "System" is Dark and
//! "Sync reduced motion setting with system" keeps its sentence.

use flaxative_platform::appearance::fake::FakeAppearance;
use flaxative_platform::appearance::{AppearanceReader, Source};

use crate::Config;

/// Where the reader reads for `config`: the fake with `--devserver`, this OS's otherwise.
#[must_use]
pub fn source_for(config: &Config) -> Source {
    if config.devserver.is_some() {
        Source::Fake(FakeAppearance::default())
    } else {
        Source::System
    }
}

/// Hands `reader`'s channels to the window.
pub fn hand_to(reader: &AppearanceReader, services: &mut flaxative_ui::Services) {
    services.system_scheme = reader.scheme();
    services.reduced_motion = reader.reduced_motion();
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use flaxative_ui::files::{FileError, SoundFileReader};
    use iced::futures::future::BoxFuture;
    use iced::theme::Mode;

    use super::*;

    struct NoFiles;

    impl SoundFileReader for NoFiles {
        fn read(
            &self,
            _path: std::path::PathBuf,
            _max_bytes: usize,
        ) -> BoxFuture<'static, Result<flaxative_core::voice::SoundBytes, FileError>> {
            Box::pin(async { Err(FileError::Unsupported) })
        }
    }

    #[test]
    fn a_devserver_run_reads_the_fake_and_a_real_run_the_system() {
        let devserver = Config {
            devserver: Some("default".to_owned()),
            ..Config::default()
        };
        assert!(matches!(source_for(&devserver), Source::Fake(_)));
        // Only matched, never started: no test reads the desktop.
        assert!(matches!(source_for(&Config::default()), Source::System));
    }

    #[test]
    fn the_window_gets_the_readers_channels() {
        let fake = FakeAppearance::new(Some(Mode::Light), None);
        let reader = AppearanceReader::start(Source::Fake(fake.clone()));
        let mut services =
            flaxative_ui::Services::new(Arc::new(NoFiles), flaxative_video::FrameBus::new());
        hand_to(&reader, &mut services);
        let scheme = services.system_scheme.expect("a scheme channel");
        let motion = services.reduced_motion.expect("a reduced-motion channel");
        assert_eq!(*scheme.borrow(), Some(Mode::Light));
        assert_eq!(flaxative_ui::app::read_reduced_motion(Some(&motion)), None);
        fake.set_reduced_motion(Some(true));
        assert_eq!(
            flaxative_ui::app::read_reduced_motion(Some(&motion)),
            Some(true)
        );
        reader.stop();
        // The channels keep their last values after the reader stops.
        assert_eq!(*scheme.borrow(), Some(Mode::Light));
    }
}
