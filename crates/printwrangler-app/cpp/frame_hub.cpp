#include "frame_hub.h"

#include <QCoreApplication>
#include <QMetaObject>
#include <QMutexLocker>
#include <QThread>

FrameHub *FrameHub::instance()
{
    // frameReady is delivered through the hub's thread's event loop, so the hub
    // must live on the GUI thread even when a camera thread gets here first;
    // otherwise no frame after the first is ever shown. printwrangler_run_app
    // also creates it up front.
    static FrameHub *hub = [] {
        auto *h = new FrameHub;
        if (auto *app = QCoreApplication::instance()) {
            h->moveToThread(app->thread());
        }
        return h;
    }();
    return hub;
}

void FrameHub::push(const QString &camera, QImage image)
{
    {
        QMutexLocker lock(&m_mutex);
        m_frames.insert(camera, std::move(image));
        if (m_pending.contains(camera)) {
            return;
        }
        m_pending.insert(camera);
    }
    QMetaObject::invokeMethod(
        this,
        [this, camera] {
            {
                QMutexLocker lock(&m_mutex);
                m_pending.remove(camera);
            }
            Q_EMIT frameReady(camera);
        },
        Qt::QueuedConnection);
}

QImage FrameHub::frame(const QString &camera) const
{
    QMutexLocker lock(&m_mutex);
    return m_frames.value(camera);
}

void printwrangler_push_frame(rust::Str camera,
                          std::int32_t width,
                          std::int32_t height,
                          std::int32_t stride,
                          rust::Slice<const std::uint8_t> rgba)
{
    if (width <= 0 || height <= 0 || stride < width * 4
        || rgba.size() < static_cast<std::size_t>(stride) * static_cast<std::size_t>(height - 1)
                             + static_cast<std::size_t>(width) * 4) {
        return;
    }
    QImage view(rgba.data(), width, height, stride, QImage::Format_RGBA8888);
    FrameHub::instance()->push(QString::fromUtf8(camera.data(), static_cast<qsizetype>(camera.size())),
                               view.copy());
}
