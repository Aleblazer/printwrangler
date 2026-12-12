#include "notifier.h"

#include <QCoreApplication>
#include <QDBusConnection>
#include <QDBusMessage>
#include <QDBusPendingCallWatcher>
#include <QDBusPendingReply>
#include <QGuiApplication>
#include <QVariantMap>
#include <QWindow>

static const QString Service = QStringLiteral("org.freedesktop.Notifications");
static const QString Path = QStringLiteral("/org/freedesktop/Notifications");
static const QString Interface = QStringLiteral("org.freedesktop.Notifications");

Notifier *Notifier::instance()
{
    // Created on the GUI thread at startup (see printwrangler_run_app).
    static Notifier *notifier = [] {
        auto *n = new Notifier;
        if (auto *app = QCoreApplication::instance()) {
            n->moveToThread(app->thread());
        }
        return n;
    }();
    return notifier;
}

Notifier::Notifier()
{
    auto bus = QDBusConnection::sessionBus();
    bus.connect(Service, Path, Interface, QStringLiteral("ActionInvoked"), this,
                SLOT(onActionInvoked(uint, QString)));
    bus.connect(Service, Path, Interface, QStringLiteral("ActivationToken"), this,
                SLOT(onActivationToken(uint, QString)));
    bus.connect(Service, Path, Interface, QStringLiteral("NotificationClosed"), this,
                SLOT(onClosed(uint, uint)));
}

void Notifier::show(const QString &title, const QString &body, bool urgent)
{
    QDBusMessage call = QDBusMessage::createMethodCall(Service, Path, Interface, QStringLiteral("Notify"));
    QVariantMap hints;
    hints.insert(QStringLiteral("desktop-entry"), QStringLiteral("org.printwrangler.PrintWrangler"));
    // Critical ones stay on screen until dismissed.
    hints.insert(QStringLiteral("urgency"), QVariant::fromValue<uchar>(urgent ? 2 : 1));
    call << QStringLiteral("PrintWrangler") << uint(0) << QStringLiteral("org.printwrangler.PrintWrangler")
         << title << body << QStringList{QStringLiteral("default"), QStringLiteral("Show")} << hints
         << int(-1);
    auto *watcher = new QDBusPendingCallWatcher(QDBusConnection::sessionBus().asyncCall(call), this);
    connect(watcher, &QDBusPendingCallWatcher::finished, this, [this](QDBusPendingCallWatcher *w) {
        QDBusPendingReply<uint> reply = *w;
        if (reply.isValid()) {
            m_ids.insert(reply.value());
        } else if (qEnvironmentVariableIsSet("PRINTWRANGLER_DEBUG")) {
            qWarning("printwrangler: notification failed: %s", qPrintable(reply.error().message()));
        }
        w->deleteLater();
    });
}

void Notifier::onActivationToken(uint id, const QString &token)
{
    // Sent just before ActionInvoked; Wayland needs it to let us take focus.
    if (m_ids.contains(id)) {
        qputenv("XDG_ACTIVATION_TOKEN", token.toUtf8());
    }
}

void Notifier::onActionInvoked(uint id, const QString &)
{
    if (!m_ids.contains(id)) {
        return;
    }
    for (QWindow *w : QGuiApplication::topLevelWindows()) {
        if (w->isVisible() || w->windowState() == Qt::WindowMinimized) {
            if (w->windowState() & Qt::WindowMinimized) {
                w->showNormal();
            }
            w->raise();
            w->requestActivate();
            break;
        }
    }
}

void Notifier::onClosed(uint id, uint)
{
    m_ids.remove(id);
}

void printwrangler_notify(rust::Str title, rust::Str body, bool urgent)
{
    const QString t = QString::fromUtf8(title.data(), static_cast<qsizetype>(title.size()));
    const QString b = QString::fromUtf8(body.data(), static_cast<qsizetype>(body.size()));
    Notifier *n = Notifier::instance();
    QMetaObject::invokeMethod(n, [n, t, b, urgent] { n->show(t, b, urgent); }, Qt::QueuedConnection);
}
