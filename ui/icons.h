#pragma once
#include <QColor>
#include <QGuiApplication>
#include <QPalette>
#include <QIcon>
#include <QIconEngine>
#include <QPainter>
#include <QPainterPath>
#include <QPixmap>
namespace icons {
enum Glyph { Shield, Power, Globe };
class Engine final : public QIconEngine {
    Glyph glyph;
    QColor color;
public:
    Engine(Glyph shape, QColor ink) : glyph(shape), color(ink) {}
    QIconEngine *clone() const override { return new Engine(glyph, color); }
    void paint(QPainter *p, const QRect &r, QIcon::Mode mode, QIcon::State) override {
        p->save();
        p->setRenderHint(QPainter::Antialiasing);
        p->translate(r.x(), r.y());
        p->scale(r.width()/24.0, r.height()/24.0);
        auto ink = color;
        if (mode == QIcon::Disabled) ink.setAlpha(100);
        p->setPen(QPen(ink, 1.7, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
        p->setBrush(Qt::NoBrush);
        QPainterPath path;
        switch (glyph) {
        case Shield:
            path.moveTo(12, 3.5); path.lineTo(19.5, 6); path.lineTo(19.5, 10.75);
            path.cubicTo(19.5, 15.5, 16, 18.75, 12, 20.5); path.cubicTo(8,18.75,4.5,15.5,4.5,10.75);
            path.lineTo(4.5,6); path.closeSubpath(); p->drawPath(path);
            p->drawLine(QPointF(8.5,12),QPointF(11,14.5)); p->drawLine(QPointF(11,14.5),QPointF(16,9.5)); break;
        case Power:
            p->drawArc(QRectF(4,4,16,16), 135*16, 270*16); p->drawLine(QPointF(12,2),QPointF(12,11)); break;
        case Globe:
            p->drawEllipse(QRectF(3,3,18,18)); p->drawEllipse(QRectF(8,3,8,18));
            p->drawLine(QPointF(3,12),QPointF(21,12)); break;
        }
        p->restore();
    }
    QPixmap pixmap(const QSize &size, QIcon::Mode mode, QIcon::State state) override {
        QPixmap map(size); map.fill(Qt::transparent);
        QPainter painter(&map); paint(&painter,QRect(QPoint(0,0),size),mode,state); return map;
    }
};
inline QIcon get(Glyph glyph, QColor color = QColor()) {
    if(!color.isValid()) color=QGuiApplication::palette().color(QPalette::WindowText);
    return QIcon(new Engine(glyph,color));
}
}
