#pragma once

#include <QHash>
#include <QImage>
#include <QMutex>
#include <QObject>
#include <QSet>
#include <QString>

#include <cstdint>

#include "rust/cxx.h"

// Latest decoded frame per camera. Camera workers push from their own threads;
// frameReady is emitted on the GUI thread, at most once per frame the GUI has
// not picked up yet, so a slow GUI drops frames instead of queueing them.
class FrameHub : public QObject
{
    Q_OBJECT

public:
    static FrameHub *instance();

    void push(const QString &camera, QImage image);
    QImage frame(const QString &camera) const;

Q_SIGNALS:
    void frameReady(const QString &camera);

private:
    mutable QMutex m_mutex;
    QHash<QString, QImage> m_frames;
    QSet<QString> m_pending;
};

// Called from Rust. Copies the RGBA pixels.
void printwrangler_push_frame(rust::Str camera,
                          std::int32_t width,
                          std::int32_t height,
                          std::int32_t stride,
                          rust::Slice<const std::uint8_t> rgba);
