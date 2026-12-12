#include "camera_view.h"

#include "frame_hub.h"

#include <QQuickWindow>
#include <QSGImageNode>
#include <QSGTexture>

CameraView::CameraView(QQuickItem *parent)
    : QQuickItem(parent)
{
    setFlag(ItemHasContents, true);
    connect(FrameHub::instance(), &FrameHub::frameReady, this, &CameraView::onFrame);
}

void CameraView::setCamera(const QString &camera)
{
    if (camera == m_camera) {
        return;
    }
    m_camera = camera;
    Q_EMIT cameraChanged();
    takeFrame(camera.isEmpty() ? QImage() : FrameHub::instance()->frame(camera));
}

void CameraView::setFill(bool fill)
{
    if (fill != m_fill) {
        m_fill = fill;
        Q_EMIT fillChanged();
        update();
    }
}

void CameraView::setFlipHorizontal(bool flip)
{
    if (flip != m_flipH) {
        m_flipH = flip;
        Q_EMIT flipChanged();
        update();
    }
}

void CameraView::setFlipVertical(bool flip)
{
    if (flip != m_flipV) {
        m_flipV = flip;
        Q_EMIT flipChanged();
        update();
    }
}

void CameraView::onFrame(const QString &camera)
{
    if (camera == m_camera) {
        takeFrame(FrameHub::instance()->frame(camera));
    }
}

void CameraView::takeFrame(QImage image)
{
    const bool had = hasFrame();
    const QSize oldSize = m_image.size();
    m_image = std::move(image);
    m_textureDirty = true;
    if (had != hasFrame()) {
        Q_EMIT hasFrameChanged();
    }
    if (oldSize != m_image.size()) {
        Q_EMIT frameSizeChanged();
    }
    update();
}

QSGNode *CameraView::updatePaintNode(QSGNode *old, UpdatePaintNodeData *)
{
    auto *node = static_cast<QSGImageNode *>(old);
    if (m_image.isNull() || width() <= 0 || height() <= 0) {
        delete node;
        return nullptr;
    }
    if (!node) {
        node = window()->createImageNode();
        node->setOwnsTexture(true); // setTexture() then deletes the previous one
        node->setFiltering(QSGTexture::Linear);
        m_textureDirty = true;
    }
    if (m_textureDirty) {
        node->setTexture(window()->createTextureFromImage(m_image));
        m_textureDirty = false;
    }

    const QSizeF img = m_image.size();
    const QRectF box = boundingRect();
    const qreal scale = m_fill ? qMax(box.width() / img.width(), box.height() / img.height())
                               : qMin(box.width() / img.width(), box.height() / img.height());
    const QSizeF shown = img * scale;
    QRectF target(box.center().x() - shown.width() / 2, box.center().y() - shown.height() / 2,
                  shown.width(), shown.height());
    QRectF source(QPointF(0, 0), img);
    if (m_fill) {
        // Crop the source rather than drawing outside the item.
        const QRectF visible = target.intersected(box);
        source = QRectF((visible.x() - target.x()) / scale, (visible.y() - target.y()) / scale,
                        visible.width() / scale, visible.height() / scale);
        target = visible;
    }
    node->setRect(target);
    node->setSourceRect(source);

    QSGImageNode::TextureCoordinatesTransformMode mode;
    if (m_flipH) {
        mode |= QSGImageNode::MirrorHorizontally;
    }
    if (m_flipV) {
        mode |= QSGImageNode::MirrorVertically;
    }
    node->setTextureCoordinatesTransform(mode);
    return node;
}
