use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn main() {
    println!("cargo:rerun-if-changed=cpp");
    CxxQtBuilder::new_qml_module(
        QmlModule::new("org.printwall.app").qml_files(["qml/Main.qml", "qml/PrinterTile.qml"]),
    )
    .qt_module("Widgets")
    .qt_module("Quick")
    .qt_module("QuickControls2")
    .include_dir("cpp")
    .cpp_files([
        "cpp/app_main.cpp",
        "cpp/frame_hub.h",
        "cpp/frame_hub.cpp",
        "cpp/camera_view.h",
        "cpp/camera_view.cpp",
    ])
    .files(["src/bridge.rs"])
    .build();
}
