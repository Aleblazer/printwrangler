#pragma once

#include <QImage>
#include <QQuickItem>
#include <QSize>
#include <QString>
#include <QtQml/qqmlregistration.h>

// Shows the latest frame FrameHub has for `camera`, uploaded straight to a GPU
// texture. Letterboxes by default; `fill` crops to cover the item instead.
class CameraView : public QQuickItem
{
    Q_OBJECT
    QML_ELEMENT
    Q_PROPERTY(QString camera READ camera WRITE setCamera NOTIFY cameraChanged)
    Q_PROPERTY(bool fill READ fill WRITE setFill NOTIFY fillChanged)
    Q_PROPERTY(bool flipHorizontal READ flipHorizontal WRITE setFlipHorizontal NOTIFY flipChanged)
    Q_PROPERTY(bool flipVertical READ flipVertical WRITE setFlipVertical NOTIFY flipChanged)
    Q_PROPERTY(bool hasFrame READ hasFrame NOTIFY hasFrameChanged)
    Q_PROPERTY(QSize frameSize READ frameSize NOTIFY frameSizeChanged)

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
    bool hasFrame() const { return !m_image.isNull(); }
    QSize frameSize() const { return m_image.size(); }

Q_SIGNALS:
    void cameraChanged();
    void fillChanged();
    void flipChanged();
    void hasFrameChanged();
    void frameSizeChanged();

protected:
    QSGNode *updatePaintNode(QSGNode *old, UpdatePaintNodeData *) override;

private:
    void onFrame(const QString &camera);
    void takeFrame(QImage image);

    QString m_camera;
    QImage m_image;
    bool m_fill = false;
    bool m_flipH = false;
    bool m_flipV = false;
    bool m_textureDirty = false;
};
