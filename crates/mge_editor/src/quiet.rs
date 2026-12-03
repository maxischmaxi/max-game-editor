//! Keeps log lines that say nothing out of the terminal.

use std::fmt::Debug;

use bevy::{
    app::App,
    log::{
        BoxedFmtLayer, Level,
        tracing_subscriber::{
            self, Layer,
            field::Visit,
            layer::{Context, Filter},
        },
    },
};
use tracing::{Event, Metadata, field::Field};

/// Errors and warnings that are none: pasting with nothing on the clipboard,
/// late events of a window that was just closed.
const NOISE: &[&str] = &[
    "Failed to get clipboard content via smithay: selection is empty",
    "for unknown winit Window Id",
];

struct Quiet;

impl<S> Filter<S> for Quiet {
    fn enabled(&self, _: &Metadata<'_>, _: &Context<'_, S>) -> bool {
        true
    }

    fn event_enabled(&self, event: &Event<'_>, _: &Context<'_, S>) -> bool {
        if *event.metadata().level() > Level::WARN {
            return true;
        }
        let mut message = Message(false);
        event.record(&mut message);
        !message.0
    }
}

/// Tells whether the message of an event is noise.
struct Message(bool);

impl Visit for Message {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        if field.name() == "message" {
            let text = format!("{value:?}");
            self.0 |= NOISE.iter().any(|noise| text.contains(noise));
        }
    }
}

/// The usual terminal output without the noise, for `LogPlugin::fmt_layer`.
pub fn layer(_: &mut App) -> Option<BoxedFmtLayer> {
    let layer = tracing_subscriber::fmt::Layer::default().with_writer(std::io::stderr);
    Some(Box::new(layer.with_filter(Quiet)))
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use bevy::log::tracing_subscriber::prelude::*;

    use super::*;

    struct Count(Arc<AtomicUsize>);

    impl<S: tracing::Subscriber> Layer<S> for Count {
        fn on_event(&self, _: &Event<'_>, _: Context<'_, S>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn an_empty_clipboard_is_not_logged() {
        let seen = Arc::new(AtomicUsize::new(0));
        let subscriber =
            tracing_subscriber::registry().with(Count(seen.clone()).with_filter(Quiet));
        tracing::subscriber::with_default(subscriber, || {
            let err = "selection is empty";
            tracing::error!("Failed to get clipboard content via smithay: {err}");
            tracing::warn!("Skipped event Destroyed for unknown winit Window Id WindowId(1)");
            assert_eq!(seen.load(Ordering::Relaxed), 0);
            tracing::error!("Failed to get clipboard content via smithay: broken pipe");
            tracing::warn!("something else");
            assert_eq!(seen.load(Ordering::Relaxed), 2);
        });
    }
}
