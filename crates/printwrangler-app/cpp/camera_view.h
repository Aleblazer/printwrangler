#pragma once

#include <QImage>
#include <QPointF>
#include <QQuickItem>
#include <QSize>
#include <QString>
#include <QtQml/qqmlregistration.h>

// Shows the latest frame FrameHub has for `camera`, uploaded straight to a GPU
// texture. Letterboxes by default; `fill` crops to cover the item instead.
// The picture is flipped, then rotated clockwise by `cameraRotation`.
// `zoom` magnifies on top of that, and `center` is the point of the picture
// (0..1, as shown, so after flipping and rotating) kept in the middle of the item.
class CameraView : public QQuickItem
{
    Q_OBJECT
    QML_ELEMENT
    Q_PROPERTY(QString camera READ camera WRITE setCamera NOTIFY cameraChanged)
    Q_PROPERTY(bool fill READ fill WRITE setFill NOTIFY fillChanged)
    Q_PROPERTY(bool flipHorizontal READ flipHorizontal WRITE setFlipHorizontal NOTIFY flipChanged)
    Q_PROPERTY(bool flipVertical READ flipVertical WRITE setFlipVertical NOTIFY flipChanged)
    // Clockwise degrees: 0, 90, 180 or 270.
    Q_PROPERTY(int cameraRotation READ cameraRotation WRITE setCameraRotation NOTIFY flipChanged)
    Q_PROPERTY(bool hasFrame READ hasFrame NOTIFY hasFrameChanged)
    Q_PROPERTY(QSize frameSize READ frameSize NOTIFY frameSizeChanged)
    Q_PROPERTY(qreal zoom READ zoom WRITE setZoom NOTIFY viewChanged)
    Q_PROPERTY(QPointF center READ center WRITE setCenter NOTIFY viewChanged)
    // Whether part of the picture is outside the item, so dragging can move it.
    Q_PROPERTY(bool canPan READ canPan NOTIFY viewChanged)
    // How many item pixels the camera's own width spans as drawn (0 before a
    // frame): the stream width worth asking for. Rotation-aware.
    Q_PROPERTY(qreal sourceWidth READ sourceWidth NOTIFY viewChanged)
    // Whether the mouse wheel zooms. Handled here rather than with a QML
    // WheelHandler, which filters by device type and so misses some wheels
    // on Wayland.
    Q_PROPERTY(bool interactive READ interactive WRITE setInteractive NOTIFY interactiveChanged)

public:
    explicit CameraView(QQuickItem *parent = nullptr);

    QString camera() const { return m_camera; }
    void setCamera(const QString &camera);
    bool fill() const { return m_fill; }
    void setFill(bool fill);
    bool flipHorizontal() const { return m_flipH; }
    void setFlipHorizontal(bool flip);
    bool flipVertical() const { return m_flipV; }
    void setFlipVertical(bool flip);
    int cameraRotation() const { return m_rotation; }
    void setCameraRotation(int degrees);
    bool hasFrame() const { return !m_image.isNull(); }
    QSize frameSize() const { return m_image.size(); }
    qreal zoom() const { return m_zoom; }
    void setZoom(qreal zoom);
    QPointF center() const { return m_center; }
    void setCenter(QPointF center);
    bool canPan() const;
    qreal sourceWidth() const { return m_image.width() * baseScale() * m_zoom; }
    bool interactive() const { return m_interactive; }
    void setInteractive(bool interactive);

    static constexpr qreal MaxZoom = 8.0;

    // Zooms by `factor`, keeping the picture point under `at` (item pixels) still.
    Q_INVOKABLE void zoomAt(qreal factor, QPointF at);
    // Moves the picture by `delta` item pixels.
    Q_INVOKABLE void panBy(QPointF delta);
    Q_INVOKABLE void resetView();

Q_SIGNALS:
    void cameraChanged();
    void fillChanged();
    void flipChanged();
    void hasFrameChanged();
    void frameSizeChanged();
    void viewChanged();
    void interactiveChanged();

protected:
    QSGNode *updatePaintNode(QSGNode *old, UpdatePaintNodeData *) override;
    void geometryChange(const QRectF &newGeometry, const QRectF &oldGeometry) override;
    void wheelEvent(QWheelEvent *event) override;

private:
    // The frame's size as shown: width and height swap at 90 and 270 degrees.
    QSizeF pictureSize() const;
    // Picture size at zoom 1: fitted or filled to the item.
    qreal baseScale() const;
    QSizeF shownSize(qreal zoom) const;
    // Top-left of the whole picture, in item pixels.
    QPointF origin() const;
    // Keeps the item covered where the picture is larger than it, centred where smaller.
    QPointF clamped(QPointF center, qreal zoom) const;
    void applyView(qreal zoom, QPointF center);
    void onFrame(const QString &camera);
    void takeFrame(QImage image);

    QString m_camera;
    QImage m_image;
    bool m_fill = false;
    bool m_flipH = false;
    bool m_flipV = false;
    int m_rotation = 0;
    bool m_textureDirty = false;
    bool m_interactive = false;
    qreal m_zoom = 1.0;
    QPointF m_center{0.5, 0.5};
};
