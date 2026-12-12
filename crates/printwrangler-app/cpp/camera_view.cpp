#include "camera_view.h"

#include "frame_hub.h"

#include <QPointingDevice>
#include <QQuickWindow>
#include <QWheelEvent>
#include <QSGImageNode>
#include <QSGTexture>
#include <QSGTransformNode>

#include <algorithm>
#include <cmath>
#include <cstdio>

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
        applyView(m_zoom, m_center);
        Q_EMIT viewChanged(); // canPan and sourceWidth follow fill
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

void CameraView::setCameraRotation(int degrees)
{
    degrees = ((degrees % 360) + 360) % 360;
    degrees -= degrees % 90;
    if (degrees != m_rotation) {
        m_rotation = degrees;
        Q_EMIT flipChanged();
        applyView(m_zoom, m_center);
        Q_EMIT viewChanged(); // the picture's shape changed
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
        // Only the aspect ratio matters, but a first frame makes the view known.
        applyView(m_zoom, m_center);
        Q_EMIT viewChanged();
    }
    update();
}

void CameraView::setZoom(qreal zoom)
{
    applyView(zoom, m_center);
}

void CameraView::setCenter(QPointF center)
{
    applyView(m_zoom, center);
}

void CameraView::setInteractive(bool interactive)
{
    if (interactive != m_interactive) {
        m_interactive = interactive;
        Q_EMIT interactiveChanged();
    }
}

void CameraView::wheelEvent(QWheelEvent *event)
{
    static const bool debug = qEnvironmentVariableIsSet("PRINTWRANGLER_DEBUG");
    if (debug) {
        const QInputDevice *dev = event->device();
        std::fprintf(stderr, "printwrangler: wheel on %s: angle %d,%d pixel %d,%d phase %d inverted %d device \"%s\" type %d\n",
                     qPrintable(m_camera), event->angleDelta().x(), event->angleDelta().y(),
                     event->pixelDelta().x(), event->pixelDelta().y(), int(event->phase()),
                     int(event->inverted()), dev ? qPrintable(dev->name()) : "", dev ? int(dev->type()) : -1);
    }
    if (!m_interactive || !hasFrame()) {
        event->ignore();
        return;
    }
    // One notch (120) zooms by 1.2; high-resolution wheels send fractions of
    // that, and touchpads may send only pixels.
    const QPoint angle = event->angleDelta();
    const QPoint pixels = event->pixelDelta();
    qreal steps = 0;
    if (!angle.isNull()) {
        steps = (angle.y() != 0 ? angle.y() : angle.x()) / 120.0;
    } else if (!pixels.isNull()) {
        steps = (pixels.y() != 0 ? pixels.y() : pixels.x()) / 50.0;
    }
    if (steps != 0) {
        zoomAt(std::pow(1.2, steps), event->position());
    }
    event->accept();
}

void CameraView::resetView()
{
    applyView(1.0, QPointF(0.5, 0.5));
}

QSizeF CameraView::pictureSize() const
{
    const QSizeF img = m_image.size();
    return m_rotation % 180 == 90 ? img.transposed() : img;
}

qreal CameraView::baseScale() const
{
    if (m_image.isNull() || width() <= 0 || height() <= 0) {
        return 0;
    }
    const QSizeF picture = pictureSize();
    const qreal sx = width() / picture.width();
    const qreal sy = height() / picture.height();
    return m_fill ? qMax(sx, sy) : qMin(sx, sy);
}

QSizeF CameraView::shownSize(qreal zoom) const
{
    return pictureSize() * (baseScale() * zoom);
}

QPointF CameraView::origin() const
{
    const QSizeF shown = shownSize(m_zoom);
    return QPointF(width() / 2 - m_center.x() * shown.width(),
                   height() / 2 - m_center.y() * shown.height());
}

bool CameraView::canPan() const
{
    const QSizeF shown = shownSize(m_zoom);
    return shown.width() > width() + 0.5 || shown.height() > height() + 0.5;
}

QPointF CameraView::clamped(QPointF center, qreal zoom) const
{
    const QSizeF shown = shownSize(zoom);
    auto axis = [](qreal c, qreal shown, qreal box) {
        if (shown <= box) {
            return 0.5;
        }
        const qreal half = box / 2 / shown;
        return std::clamp(c, half, 1 - half);
    };
    if (shown.isEmpty()) {
        // Not known yet: keep what was asked for, to clamp once a frame arrives.
        return QPointF(std::clamp(center.x(), 0.0, 1.0), std::clamp(center.y(), 0.0, 1.0));
    }
    return QPointF(axis(center.x(), shown.width(), width()), axis(center.y(), shown.height(), height()));
}

void CameraView::applyView(qreal zoom, QPointF center)
{
    if (!std::isfinite(zoom) || !std::isfinite(center.x()) || !std::isfinite(center.y())) {
        return;
    }
    zoom = std::clamp(zoom, 1.0, MaxZoom);
    center = clamped(center, zoom);
    if (zoom != m_zoom || center != m_center) {
        m_zoom = zoom;
        m_center = center;
        Q_EMIT viewChanged();
        update();
    }
}

void CameraView::zoomAt(qreal factor, QPointF at)
{
    const QSizeF before = shownSize(m_zoom);
    if (before.isEmpty() || factor <= 0) {
        return;
    }
    const QPointF o = origin();
    const QPointF p((at.x() - o.x()) / before.width(), (at.y() - o.y()) / before.height());
    const qreal zoom = std::clamp(m_zoom * factor, 1.0, MaxZoom);
    const QSizeF after = before * (zoom / m_zoom);
    // Where the picture's top-left must go for p to stay under `at`.
    const QPointF newOrigin(at.x() - p.x() * after.width(), at.y() - p.y() * after.height());
    applyView(zoom, QPointF((width() / 2 - newOrigin.x()) / after.width(),
                            (height() / 2 - newOrigin.y()) / after.height()));
}

void CameraView::panBy(QPointF delta)
{
    const QSizeF shown = shownSize(m_zoom);
    if (shown.isEmpty()) {
        return;
    }
    applyView(m_zoom, QPointF(m_center.x() - delta.x() / shown.width(),
                              m_center.y() - delta.y() / shown.height()));
}

void CameraView::geometryChange(const QRectF &newGeometry, const QRectF &oldGeometry)
{
    QQuickItem::geometryChange(newGeometry, oldGeometry);
    if (newGeometry.size() != oldGeometry.size()) {
        applyView(m_zoom, m_center);
        Q_EMIT viewChanged(); // sourceWidth follows the item size
    }
}

QSGNode *CameraView::updatePaintNode(QSGNode *old, UpdatePaintNodeData *)
{
    auto *root = static_cast<QSGTransformNode *>(old);
    if (m_image.isNull() || width() <= 0 || height() <= 0) {
        delete root;
        return nullptr;
    }
    QSGImageNode *node = nullptr;
    if (!root) {
        root = new QSGTransformNode;
        node = window()->createImageNode();
        node->setOwnsTexture(true); // setTexture() then deletes the previous one
        node->setFiltering(QSGTexture::Linear);
        root->appendChildNode(node);
        m_textureDirty = true;
    } else {
        node = static_cast<QSGImageNode *>(root->firstChild());
    }
    if (m_textureDirty) {
        node->setTexture(window()->createTextureFromImage(m_image));
        m_textureDirty = false;
    }

    const QSizeF img = m_image.size();
    const qreal scale = baseScale() * m_zoom;
    // Everything up to here is in the shown (flipped and rotated) picture.
    const QRectF whole(origin(), pictureSize() * scale);
    // Crop the source rather than drawing outside the item.
    const QRectF target = whole.intersected(boundingRect());
    const QRectF shown((target.x() - whole.x()) / scale, (target.y() - whole.y()) / scale,
                       target.width() / scale, target.height() / scale);
    // Undo the rotation: the same region in the flipped frame's pixels.
    QRectF flipped;
    switch (m_rotation) {
    case 90:
        flipped = QRectF(shown.y(), img.height() - shown.right(), shown.height(), shown.width());
        break;
    case 180:
        flipped = QRectF(img.width() - shown.right(), img.height() - shown.bottom(), shown.width(), shown.height());
        break;
    case 270:
        flipped = QRectF(img.width() - shown.bottom(), shown.x(), shown.height(), shown.width());
        break;
    default:
        flipped = shown;
    }
    // Mirroring flips within the source rect, so pick the rect from the
    // mirrored side.
    QRectF source = flipped;
    if (m_flipH) {
        source.moveLeft(img.width() - flipped.right());
    }
    if (m_flipV) {
        source.moveTop(img.height() - flipped.bottom());
    }
    // Drawn unrotated around the target's centre, then turned into place.
    const QPointF c = target.center();
    const QSizeF drawn = m_rotation % 180 == 90 ? target.size().transposed() : target.size();
    node->setRect(QRectF(c.x() - drawn.width() / 2, c.y() - drawn.height() / 2, drawn.width(), drawn.height()));
    node->setSourceRect(source);
    QMatrix4x4 m;
    m.translate(c.x(), c.y());
    m.rotate(m_rotation, 0, 0, 1);
    m.translate(-c.x(), -c.y());
    root->setMatrix(m);

    QSGImageNode::TextureCoordinatesTransformMode mode;
    if (m_flipH) {
        mode |= QSGImageNode::MirrorHorizontally;
    }
    if (m_flipV) {
        mode |= QSGImageNode::MirrorVertically;
    }
    node->setTextureCoordinatesTransform(mode);
    return root;
}
