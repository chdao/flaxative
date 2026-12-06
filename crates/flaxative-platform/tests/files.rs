//! `SoundFiles`: reads a picked file off the UI's executor, refuses one over the limit.

use std::fs::File;
use std::sync::Arc;

use flaxative_platform::files::SoundFiles;
use flaxative_ui::files::{FileError, SoundFileReader};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reads_a_file_from_a_thread_without_tokio() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("boing.ogg");
    std::fs::write(&path, b"OggS sound").expect("write");
    let reader: Arc<dyn SoundFileReader> = Arc::new(SoundFiles::new());

    let future = reader.read(path, 1024);
    // iced polls on its own executor; the read hops onto the runtime it was created on.
    let result = std::thread::spawn(move || block_on(future))
        .join()
        .expect("thread");
    assert_eq!(result.expect("read").as_ref(), b"OggS sound");
}

#[tokio::test]
async fn a_file_over_the_limit_is_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("long.wav");
    // Sparse: its size says it is too large; nothing has to be read to know.
    File::create(&path)
        .and_then(|file| file.set_len(64 * 1024 * 1024))
        .expect("create");

    let result = SoundFiles::new().read(path, 20 * 1024 * 1024).await;
    assert_eq!(
        result.map(|bytes| bytes.as_ref().len()),
        Err(FileError::TooLarge)
    );

    let exact = dir.path().join("exact.wav");
    std::fs::write(&exact, [7u8; 16]).expect("write");
    assert_eq!(
        SoundFiles::new()
            .read(exact.clone(), 16)
            .await
            .map(|bytes| bytes.as_ref().len()),
        Ok(16)
    );
    assert_eq!(
        SoundFiles::new()
            .read(exact, 15)
            .await
            .map(|bytes| bytes.as_ref().len()),
        Err(FileError::TooLarge)
    );
}

#[tokio::test]
async fn a_missing_file_is_an_error_not_a_panic() {
    let dir = tempfile::tempdir().expect("temp dir");
    let result = SoundFiles::new()
        .read(dir.path().join("nothing.mp3"), 1024)
        .await;
    assert!(matches!(result, Err(FileError::Io(_))));
}

/// A tiny executor without any tokio context.
fn block_on<F: Future>(future: F) -> F::Output {
    use std::task::{Context, Poll, Wake, Waker};
    use std::thread::Thread;

    struct ThreadWaker(Thread);
    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }

    let mut future = std::pin::pin!(future);
    let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::park(),
        }
    }
}
