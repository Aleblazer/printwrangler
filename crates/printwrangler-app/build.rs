use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn main() {
    println!("cargo:rerun-if-changed=cpp");
    println!("cargo:rerun-if-changed=icons");
    println!("cargo:rerun-if-changed=resources.qrc");
    CxxQtBuilder::new_qml_module(QmlModule::new("org.printwrangler.app").qml_files([
        "qml/Main.qml",
        "qml/PrinterTile.qml",
        "qml/SettingsPage.qml",
        "qml/PrinterDialog.qml",
        "qml/ConsolePanel.qml",
    ]))
    .qt_module("Widgets")
    .qt_module("Quick")
    .qt_module("QuickControls2")
    .qt_module("DBus")
    .qrc("resources.qrc")
    .include_dir("cpp")
    .cpp_files([
        "cpp/app_main.cpp",
        "cpp/frame_hub.h",
        "cpp/frame_hub.cpp",
        "cpp/camera_view.h",
        "cpp/camera_view.cpp",
        "cpp/notifier.h",
        "cpp/notifier.cpp",
    ])
    .files(["src/bridge.rs"])
    .build();
}
