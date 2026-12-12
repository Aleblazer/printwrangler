#include "app_main.h"
#include "frame_hub.h"
#include "notifier.h"

#include <QApplication>
#include <QDir>
#include <QIcon>
#include <QLibraryInfo>
#include <QMetaObject>
#include <QVariant>
#include <QQmlApplicationEngine>
#include <QQuickStyle>
#include <QQuickWindow>
#include <QTimer>
#include <QUrl>

// The Plasma style is used when it is installed (it needs QApplication, since it
// draws through QStyle). Elsewhere, e.g. on Niri or Hyprland without
// qqc2-desktop-style, Qt's own default style is left alone.
static void pickStyle()
{
    if (!qEnvironmentVariableIsEmpty("QT_QUICK_CONTROLS_STYLE")) {
        return;
    }
    const QDir imports(QLibraryInfo::path(QLibraryInfo::QmlImportsPath));
    if (imports.exists(QStringLiteral("org/kde/desktop"))) {
        QQuickStyle::setStyle(QStringLiteral("org.kde.desktop"));
    }
}

// PRINTWRANGLER_GRAB=out.png saves the window after PRINTWRANGLER_GRAB_DELAY ms
// (default 6000) and quits; PRINTWRANGLER_SIZE=WxH sets the window size first.
// Used to check layouts at different window shapes.
static void setUpGrab(QQmlApplicationEngine &engine)
{
    auto *window = qobject_cast<QQuickWindow *>(engine.rootObjects().constFirst());
    if (!window) {
        return;
    }
    const QStringList size = qEnvironmentVariable("PRINTWRANGLER_SIZE").split(QLatin1Char('x'));
    if (size.size() == 2) {
        // After Main.qml has restored the remembered size.
        QTimer::singleShot(300, window, [window, size] {
            window->resize(size[0].toInt(), size[1].toInt());
        });
    }
    // PRINTWRANGLER_OPEN=settings|add|about|edit:<key>|console:<key> opens that page.
    const QString open = qEnvironmentVariable("PRINTWRANGLER_OPEN");
    if (!open.isEmpty()) {
        QTimer::singleShot(1500, window, [window, open] {
            if (open == QLatin1String("about")) {
                QMetaObject::invokeMethod(window, "openAbout");
            } else if (open.startsWith(QLatin1String("console:"))) {
                QMetaObject::invokeMethod(window, "openConsole", Q_ARG(QVariant, open.mid(8)));
            } else {
                const QString key = open == QLatin1String("add") ? QStringLiteral("+")
                                  : open.startsWith(QLatin1String("edit:")) ? open.mid(5)
                                  : QString();
                QMetaObject::invokeMethod(window, "openSettings", Q_ARG(QVariant, key));
            }
        });
    }
    const QString path = qEnvironmentVariable("PRINTWRANGLER_GRAB");
    if (path.isEmpty()) {
        return;
    }
    bool ok = false;
    int delay = qEnvironmentVariableIntValue("PRINTWRANGLER_GRAB_DELAY", &ok);
    QTimer::singleShot(ok ? delay : 6000, window, [window, path] {
        window->grabWindow().save(path);
        QCoreApplication::quit();
    });
}

int printwrangler_run_app()
{
    static int argc = 1;
    static char name[] = "printwrangler";
    static char *argv[] = {name, nullptr};

    QApplication app(argc, argv);
    QApplication::setOrganizationDomain(QStringLiteral("printwrangler.org"));
    QApplication::setApplicationName(QStringLiteral("printwrangler"));
    QApplication::setApplicationDisplayName(QStringLiteral("PrintWrangler"));
    QApplication::setDesktopFileName(QStringLiteral("org.printwrangler.PrintWrangler"));
    // The installed theme icon, or the built-in copy when run from the build tree.
    QApplication::setWindowIcon(QIcon::fromTheme(QStringLiteral("org.printwrangler.PrintWrangler"),
                                                 QIcon(QStringLiteral(":/printwrangler/icon.svg"))));
    pickStyle();
    // Before QML starts any camera or printer: see FrameHub::instance().
    FrameHub::instance();
    Notifier::instance();

    QQmlApplicationEngine engine;
    engine.load(QUrl(QStringLiteral("qrc:/qt/qml/org/printwrangler/app/qml/Main.qml")));
    if (engine.rootObjects().isEmpty()) {
        return 1;
    }
    setUpGrab(engine);
    return QApplication::exec();
}
