#pragma once

#include <QObject>
#include <QSet>
#include <QString>

#include "rust/cxx.h"

// Desktop notifications over the freedesktop D-Bus interface, which KDE and
// the usual Niri and Hyprland daemons (mako, dunst, swaync) all serve.
// Clicking one brings the window forward. Lives on the GUI thread.
class Notifier : public QObject
{
    Q_OBJECT

public:
    static Notifier *instance();
    void show(const QString &title, const QString &body, bool urgent);

private Q_SLOTS:
    void onActionInvoked(uint id, const QString &action);
    void onActivationToken(uint id, const QString &token);
    void onClosed(uint id, uint reason);

private:
    Notifier();
    QSet<uint> m_ids;
};

// Called from Rust, from any thread.
void printwrangler_notify(rust::Str title, rust::Str body, bool urgent);
