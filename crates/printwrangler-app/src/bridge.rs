//! The QObject QML talks to, and the C++ functions Rust calls.

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    unsafe extern "C++" {
        include!("app_main.h");
        #[cxx_name = "printwrangler_run_app"]
        fn run_app() -> i32;
    }

    unsafe extern "C++" {
        include!("notifier.h");
        /// Thread-safe: shows a desktop notification over D-Bus.
        #[cxx_name = "printwrangler_notify"]
        fn notify(title: &str, body: &str, urgent: bool);
    }

    unsafe extern "C++" {
        include!("frame_hub.h");
        /// Thread-safe: copies the pixels and wakes the GUI thread.
        #[cxx_name = "printwrangler_push_frame"]
        fn push_frame(camera: &str, width: i32, height: i32, stride: i32, rgba: &[u8]);
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(QString, state_json, cxx_name = "stateJson")]
        type Backend = super::BackendRust;

        /// JSON commands, e.g. `{"type": "viewport", "camera": id, "width": w, "height": h}`.
        #[qinvokable]
        fn command(self: &Backend, json: &QString);

        /// A printer's console lines after `seq`, as JSON:
        /// `{"reset": bool, "generation": n, "lines": [{seq, time, kind, text}]}`.
        #[qinvokable]
        fn console_since(self: &Backend, key: &QString, generation: f64, seq: f64) -> QString;

        /// Columns of the best-fit grid for `count` tiles of `aspect` (w/h).
        #[qinvokable]
        fn grid_columns(
            self: &Backend,
            count: i32,
            width: f64,
            height: f64,
            aspect: f64,
            spacing: f64,
        ) -> i32;
    }

    impl cxx_qt::Threading for Backend {}
    impl cxx_qt::Initialize for Backend {}
}

pub use qobject::run_app;

use core::pin::Pin;
use std::sync::{Arc, Mutex};

use cxx_qt::{CxxQtThread, Threading};
use cxx_qt_lib::QString;
use printwrangler_core::config::Config;
use printwrangler_core::notify::Notice;

use crate::camera::FrameSink;
use crate::runtime::{self, UiSink};
use qobject::Backend;

#[derive(Default)]
pub struct BackendRust {
    state_json: QString,
}

/// Printers and where they came from, set by `main` and claimed once when QML
/// creates the Backend.
pub static PENDING: Mutex<Option<(Config, runtime::Source)>> = Mutex::new(None);

struct QtSink(CxxQtThread<Backend>);

impl UiSink for QtSink {
    fn state(&self, json: String) {
        let _ = self.0.queue(move |backend: Pin<&mut Backend>| {
            backend.set_state_json(QString::from(json.as_str()));
        });
    }

    fn notify(&self, notice: &Notice) {
        qobject::notify(&notice.title, &notice.body, notice.kind.urgent());
    }
}

pub fn qt_frame_sink() -> FrameSink {
    Arc::new(|camera, width, height, stride, rgba| {
        qobject::push_frame(camera, width as i32, height as i32, stride as i32, rgba);
    })
}

impl cxx_qt::Initialize for Backend {
    fn initialize(self: Pin<&mut Self>) {
        if let Some((config, source)) = PENDING.lock().unwrap().take() {
            runtime::start(
                config,
                source,
                qt_frame_sink(),
                Box::new(QtSink(self.qt_thread())),
            );
        }
    }
}

impl Backend {
    pub fn command(&self, json: &QString) {
        runtime::dispatch(&json.to_string());
    }

    pub fn console_since(&self, key: &QString, generation: f64, seq: f64) -> QString {
        QString::from(
            runtime::console_since(
                &key.to_string(),
                generation.max(0.0) as u64,
                seq.max(0.0) as u64,
            )
            .as_str(),
        )
    }

    pub fn grid_columns(
        &self,
        count: i32,
        width: f64,
        height: f64,
        aspect: f64,
        spacing: f64,
    ) -> i32 {
        printwrangler_core::grid::best_fit(count.max(0) as u32, width, height, aspect, spacing)
            .columns as i32
    }
}
