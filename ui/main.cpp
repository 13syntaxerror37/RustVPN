#include <QLocale>
#include <QRegularExpression>
#include <QVersionNumber>
#include "diagnostics.h"
#include "icons.h"
#include <QAbstractButton>
#include <QAbstractItemModel>
#include <QAction>
#include <QApplication>
#include <QButtonGroup>
#include <QCloseEvent>
#include <QComboBox>
#include <QDebug>
#include <QDesktopServices>
#include <QDir>
#include <QElapsedTimer>
#include <QEvent>
#include <QEventLoop>
#include <QProcess>
#include <QProcessEnvironment>
#include <QProgressBar>
#include <QDialog>
#include <QFrame>
#include <QFile>
#include <QFileInfo>
#include <QSaveFile>
#include <QFileDialog>
#include <QFontDatabase>
#include <QPalette>
#include <QHBoxLayout>
#include <QImage>
#include <QStyleOption>
#include <QHash>
#include <QJsonDocument>
#include <QJsonArray>
#include <QJsonObject>
#include <QLabel>
#include <QLockFile>
#include <QMenu>
#include <QMouseEvent>
#include <QPointer>
#include <QWindow>
#include <QMetaObject>
#include <QPainter>
#include <QStringList>
#include <QPushButton>
#include <QMap>
#include <QSettings>
#include <QSizePolicy>
#include <QSignalBlocker>
#include <QStandardPaths>
#include <QStackedWidget>
#include <QStyle>
#include <QSystemTrayIcon>
#include <QTabBar>
#include <QTimer>
#include <QTemporaryDir>
#include <QUrl>
#include <QVBoxLayout>
#include <QThreadPool>
#include <algorithm>
#include <utility>
#include <cstdio>
#include <cstring>
#ifdef _WIN32
#include <QSettings>
#include <windows.h>
#include <shellapi.h>
#else
#include <unistd.h>
#endif
#include <memory>

#ifdef _WIN32
#define MUSTELA_PROTON_HINT "Generate a WireGuard configuration in your Proton account."
#else
#define MUSTELA_PROTON_HINT "Generate a Linux WireGuard profile in your Proton account."
#endif
extern "C" {
char *mustela_request(const char *, const char *, const char *);
void mustela_free(char *);
}
static QJsonObject invoke(const QString &action, const QString &a = {}, const QString &b = {}) {
    const auto aa=action.toUtf8(), ba=a.toUtf8(), ca=b.toUtf8();
    char *raw=mustela_request(aa.constData(),ba.constData(),ca.constData());
    const auto doc=QJsonDocument::fromJson(raw ? QByteArray(raw) : QByteArray());
    mustela_free(raw);
    if (doc.isObject()) return doc.object();
    return {{"ok",false},{"message",QStringLiteral("Controller returned invalid data.")}};
}
static void qtLog(QtMsgType type, const QMessageLogContext &, const QString &text) {
    const char *level=type==QtDebugMsg ? "DEBUG" : type==QtInfoMsg ? "INFO"
        : type==QtWarningMsg ? "WARN" : type==QtCriticalMsg ? "ERROR" : "FATAL";
    diagnostics::append(level,text.toUtf8().toStdString());
}
extern "C" void mustela_log_backend(const char *level, const char *message) noexcept {
    try { if (level && message) diagnostics::append(level,message); }
    catch (...) {}
}
#ifndef _WIN32
// Only the service runs the Go MASQUE transport. These definitions satisfy the
// shared Rust core, so the desktop process carries no Go runtime.
extern "C" char *mustela_masque_endpoint() { return nullptr; }
extern "C" char *mustela_masque_start(int) { return strdup("MASQUE runs in the Mustela VPN service."); }
extern "C" void mustela_masque_stop() {}
#endif
static QLabel *label(const QString &text, const char *name = "") {
    auto *widget=new QLabel(text); widget->setObjectName(QLatin1String(name));
    widget->setTextFormat(Qt::PlainText); return widget;
}
static QFrame *panel(const char *name) { auto *w=new QFrame; w->setObjectName(QLatin1String(name)); return w; }
static void setupDialog(QDialog &dialog,const QString &title,const QString &body,bool rich=false) {
    dialog.setWindowTitle(title);
    dialog.setFixedWidth(384);
    dialog.setStyleSheet(QStringLiteral(
        "QDialog { background:palette(window); }"
        "QLabel#promptTitle { font-size:17px; font-weight:600; }"
        "QPushButton { padding:6px 14px; min-height:18px; border-radius:10px;"
        " background:palette(alternate-base); border:1px solid palette(mid); }"
        "QPushButton:default { color:#15271e; background:#9ecfb0; border-color:#9ecfb0; }"
        "QPushButton:hover { border-color:#9ecfb0; }"
        "QProgressBar { border:0; border-radius:4px; background:palette(alternate-base); }"
        "QProgressBar::chunk { border-radius:4px; background:#9ecfb0; }"));
    auto *box=new QVBoxLayout(&dialog);
    box->setContentsMargins(18,16,18,16);
    box->setSpacing(12);
    box->addWidget(label(title,"promptTitle"));
    auto *description=label(body);
    description->setWordWrap(true);
    if (rich) {
        description->setTextFormat(Qt::RichText);
        description->setOpenExternalLinks(true);
    }
    box->addWidget(description);
}

static bool prompt(QWidget *parent,const QString &title,const QString &body,
                   const QString &action={},bool rich=false) {
    QDialog dialog(parent);
    setupDialog(dialog,title,body,rich);
    auto *buttons=new QHBoxLayout;
    buttons->addStretch();
    if (!action.isEmpty()) {
        auto *cancel=new QPushButton(QStringLiteral("Cancel"));
        QObject::connect(cancel,&QPushButton::clicked,&dialog,&QDialog::reject);
        buttons->addWidget(cancel);
    }
    auto *primary=new QPushButton(action.isEmpty()?QStringLiteral("Done"):action);
    primary->setDefault(true);
    QObject::connect(primary,&QPushButton::clicked,&dialog,&QDialog::accept);
    buttons->addWidget(primary);
    static_cast<QVBoxLayout *>(dialog.layout())->addLayout(buttons);
    return dialog.exec()==QDialog::Accepted;
}

static const QString installedService=QStringLiteral("/usr/local/mustela/mustela-service");
static QString installedLauncher() {
    return QDir::home().filePath(QStringLiteral(".local/bin/mustela"));
}

static QString appImage() {
    return qEnvironmentVariable("APPIMAGE");
}

static QProcessEnvironment hostEnvironment() {
    auto environment=QProcessEnvironment::systemEnvironment();
    for (const auto *name : {"LD_LIBRARY_PATH","LD_PRELOAD","QT_PLUGIN_PATH","APPIMAGE","APPDIR","TARGET_APPIMAGE","MUSTELA_APPIMAGE","APPIMAGE_EXTRACT_AND_RUN","OWD","ARGV0"}) {
        environment.remove(QLatin1String(name));
    }
    return environment;
}

static bool startInstalledImage() {
    QProcess launch;
    launch.setProgram(installedLauncher());
    launch.setProcessEnvironment(hostEnvironment());
    launch.setWorkingDirectory(QDir::homePath());
    launch.setStandardInputFile(QProcess::nullDevice());
    launch.setStandardOutputFile(QProcess::nullDevice());
    launch.setStandardErrorFile(QProcess::nullDevice());
    return launch.startDetached();
}

static bool installAppImage(QWidget *parent,const QString &image,const QStringList &arguments) {
    QProcess process;
    auto environment=hostEnvironment();
    environment.insert(QStringLiteral("APPIMAGE_EXTRACT_AND_RUN"),QStringLiteral("1"));
    process.setProcessEnvironment(environment);
    process.setProcessChannelMode(QProcess::MergedChannels);
    process.start(image,arguments);
    if (!process.waitForStarted()) {
        prompt(parent,QStringLiteral("Couldn’t start installation"),process.errorString());
        return false;
    }
    QDialog progress(parent);
    setupDialog(progress,QStringLiteral("Setting up Mustela VPN"),
        QStringLiteral("Approve the system service change in your desktop’s authorization prompt."));
    auto *activity=new QProgressBar;
    activity->setRange(0,0);
    activity->setTextVisible(false);
    activity->setFixedHeight(6);
    static_cast<QVBoxLayout *>(progress.layout())->addWidget(activity);
    progress.setWindowModality(Qt::ApplicationModal);
    progress.setWindowFlag(Qt::WindowCloseButtonHint,false);
    progress.show();
    if (process.state()!=QProcess::NotRunning) {
        QEventLoop finished;
        QObject::connect(&process,qOverload<int,QProcess::ExitStatus>(&QProcess::finished),&finished,&QEventLoop::quit);
        finished.exec();
    }
    progress.hide();
    if (process.exitStatus()==QProcess::NormalExit && process.exitCode()==0) return true;
    const auto message=QString::fromUtf8(process.readAll()).trimmed();
    prompt(parent,QStringLiteral("Installation stopped"),
        message.isEmpty()?QStringLiteral("Installation was cancelled or administrator authorization was unavailable."):message.right(1200));
    return false;
}

class Switch final : public QAbstractButton {
public:
    explicit Switch(const QString &name) {
        setCheckable(true); setFixedSize(48,28); setCursor(Qt::PointingHandCursor);
        setAccessibleName(name);
    }
protected:
    void paintEvent(QPaintEvent *) override {
        QPainter p(this); p.setRenderHint(QPainter::Antialiasing);
        if (!isEnabled()) p.setOpacity(.65);
        const auto foreground=palette().color(QPalette::Active,QPalette::WindowText);
        const auto mint=QColor("#9ecfb0");
        p.setPen(QPen(isChecked()?mint:foreground,1));
        p.setBrush(isChecked()?mint:palette().color(QPalette::Window));
        p.drawRoundedRect(QRectF(1,1,46,26),13,13);
        p.setPen(Qt::NoPen);
        p.setBrush(isChecked()?QColor("#142822"):foreground);
        p.drawEllipse(QPointF(isChecked()?34:14,14),9,9);
    }
};
class PillTabs final : public QTabBar {
public:
    PillTabs(const QColor &fill, const QColor &ink, const QColor &muted)
        : fill(fill), ink(ink), muted(muted) {
        setExpanding(false);
        setCursor(Qt::PointingHandCursor);
        setAccessibleName(QStringLiteral("Mustela VPN pages"));
    }
protected:
    QSize tabSizeHint(int index) const override {
        return {fontMetrics().horizontalAdvance(tabText(index))+22, 30};
    }
    void paintEvent(QPaintEvent *) override {
        QPainter painter(this);
        painter.setRenderHint(QPainter::Antialiasing);
        for (int index=0; index<count(); ++index) {
            const auto bounds=tabRect(index);
            const bool selected=index==currentIndex();
            if (selected) {
                painter.setPen(Qt::NoPen);
                painter.setBrush(fill);
                painter.drawRoundedRect(QRectF(bounds).adjusted(1,0,-1,0),15,15);
            }
            painter.setPen(selected?ink:muted);
            painter.drawText(bounds,Qt::AlignCenter,tabText(index));
        }
    }
private:
    QColor fill, ink, muted;
};

class RoundedCombo final : public QComboBox {
public:
    RoundedCombo() {
        popup.setObjectName(QStringLiteral("comboPopup"));
        popup.setWindowFlag(Qt::NoDropShadowWindowHint);
        popup.setAttribute(Qt::WA_TranslucentBackground);
        connect(&popup,&QMenu::triggered,this,[this](QAction *action){
            setCurrentIndex(action->data().toInt());
        });
    }

    void showPopup() override {
        popup.clear();
        popup.setMinimumWidth(width());
        for (int index=0; index<count(); ++index) {
            auto *item=popup.addAction(itemText(index));
            item->setData(index);
            item->setCheckable(true);
            item->setChecked(index==currentIndex());
            item->setEnabled(model()->flags(model()->index(index,modelColumn(),rootModelIndex())).testFlag(Qt::ItemIsEnabled));
        }
        if (!popup.isEmpty()) popup.popup(mapToGlobal(QPoint(0,height()+4)));
    }

    void hidePopup() override {
        popup.hide();
        QComboBox::hidePopup();
    }
protected:
    void paintEvent(QPaintEvent *event) override {
        QComboBox::paintEvent(event);
        QStyleOptionComboBox option;
        initStyleOption(&option);
        const auto area=style()->subControlRect(QStyle::CC_ComboBox,&option,QStyle::SC_ComboBoxArrow,this);
        const QPointF center=area.center();
        QPainter painter(this);
        painter.setRenderHint(QPainter::Antialiasing);
        painter.setPen(QPen(option.palette.color(QPalette::ButtonText),1.5,Qt::SolidLine,Qt::RoundCap,Qt::RoundJoin));
        QPainterPath chevron(center+QPointF(-3,-1));
        chevron.lineTo(center+QPointF(0,2));
        chevron.lineTo(center+QPointF(3,-1));
        painter.drawPath(chevron);
    }
private:
    QMenu popup{this};
};

static QIcon brand(const char *name) {
    return QIcon(QStringLiteral(":/mustela/assets/")+QString::fromLatin1(name)+QStringLiteral(".png"));
}
static QVBoxLayout *settingsLayout(QWidget *panel) {
    auto *rows=new QVBoxLayout(panel);
    rows->setContentsMargins(12,8,12,8);
    rows->setSpacing(6);
    rows->setAlignment(Qt::AlignTop);
    return rows;
}
static QVBoxLayout *providerLayout(QWidget *page) {
    auto *box=new QVBoxLayout(page);
    box->setContentsMargins(0,12,0,0);
    box->setSpacing(8);
    return box;
}
class ProviderCard final : public QWidget {
    QColor accent, border;
    QLabel *name=nullptr;
public:
    QPushButton *choice;
    ProviderCard(const QString &title, const QIcon &icon, const QStringList &tags, const QUrl &policy,
                 const QColor &highlight, const QColor &outline, const QColor &mutedText) : accent(highlight), border(outline) {
        setObjectName(QStringLiteral("providerCard"));
        setFixedHeight(44);
        auto *row=new QHBoxLayout(this);
        row->setContentsMargins(2,2,10,2);
        row->setSpacing(5);
        choice=new QPushButton;
        choice->setObjectName(QStringLiteral("providerChoice"));
        choice->setCheckable(true);
        choice->setSizePolicy(QSizePolicy::Expanding,QSizePolicy::Expanding);
        choice->setAccessibleName(title);
        choice->setCursor(Qt::PointingHandCursor);
        auto *content=new QHBoxLayout(choice);
        content->setContentsMargins(9,0,0,0);
        content->setSpacing(7);
        auto *image=new QLabel;
        image->setAlignment(Qt::AlignCenter);
        image->setPixmap(icon.pixmap(QSize(28,28),devicePixelRatioF()));
        image->setFixedSize(32,32);
        content->addWidget(image);
        name=label(title,"providerTitle");
        if (!tags.isEmpty()) {
            name->setTextFormat(Qt::RichText);
            name->setText(title.toHtmlEscaped()+QStringLiteral("  <span style='font-size:11px; font-weight:normal; color:%1'>%2</span>")
                .arg(mutedText.name(),tags.join(QStringLiteral(" · ")).toHtmlEscaped()));
        }
        content->addWidget(name);
        content->addStretch();
        for (auto *child : choice->findChildren<QWidget *>()) child->setAttribute(Qt::WA_TransparentForMouseEvents);
        row->addWidget(choice,1);
        connect(choice,&QPushButton::toggled,this,[this]{update();});
        if (!policy.isEmpty() && policy.isValid()) {
            auto *link=new QLabel(QStringLiteral("<a href='policy'>Privacy Policy</a>"));
            link->setObjectName(QStringLiteral("privacyLink"));
            link->setTextFormat(Qt::RichText);
            link->setTextInteractionFlags(Qt::LinksAccessibleByMouse);
            link->setToolTip(QStringLiteral("Open the provider’s privacy policy in your browser."));
            connect(link,&QLabel::linkActivated,this,[policy]{QDesktopServices::openUrl(policy);});
            row->addWidget(link);
        }
    }
    void setDimmed(bool dimmed) {
        if (name->property("dimmed").toBool()==dimmed) return;
        name->setProperty("dimmed",dimmed);
        name->style()->unpolish(name);
        name->style()->polish(name);
        name->update();
    }
protected:
    void paintEvent(QPaintEvent *) override {
        QPainter painter(this);
        painter.setRenderHint(QPainter::Antialiasing);
        const bool selected=choice->isChecked();
        painter.setPen(QPen(selected?accent:border,1));
        painter.setBrush(palette().color(selected?QPalette::AlternateBase:QPalette::Base));
        painter.drawRoundedRect(QRectF(rect()).adjusted(.5,.5,-.5,-.5),12,12);
    }

};
class Window final : public QWidget {
public:
    Window(const QString &path,const QString &settingsPath,bool smoke) : settings(settingsPath,QSettings::IniFormat),logPath(path) {
        setWindowTitle(QStringLiteral("Mustela VPN"));
        setFixedSize(548,450); setWindowFlag(Qt::WindowMaximizeButtonHint,false);
        setAutoFillBackground(true);
        const auto colors=palette();
        const auto foreground=colors.color(QPalette::WindowText);
        const auto background=colors.color(QPalette::Window);
        accent=QColor("#9ecfb0");
        setWindowIcon(brand("mustela"));
        const auto blend=[&](int weight){
            const auto mix=[weight](int a,int b){return (a*weight+b*(100-weight))/100;};
            return QColor(mix(foreground.red(),background.red()),
                mix(foreground.green(),background.green()),mix(foreground.blue(),background.blue()));
        };
        accentInk=QColor("#15271e");
        cardBorder=blend(27);
        mutedText=blend(65);
        QFile stylesheet(QStringLiteral(":/mustela/style.qss"));
        if (stylesheet.open(QIODevice::ReadOnly)) {
            setStyleSheet(QString::fromUtf8(stylesheet.readAll())
                .replace(QStringLiteral("@muted@"),mutedText.name())
                .replace(QStringLiteral("@cardBorder@"),cardBorder.name())
                .replace(QStringLiteral("@settingsText@"),foreground.name())
                .replace(QStringLiteral("@accent@"),accent.name())
                .replace(QStringLiteral("@accentInk@"),accentInk.name()));
        }
        auto *root=new QVBoxLayout(this); root->setContentsMargins(18,14,18,12); root->setSpacing(8);
        auto *header=new QHBoxLayout; header->setSpacing(10);
        auto *pageTitle=label(QStringLiteral("Mustela VPN"),"title");
        auto *mark=new QLabel;
        mark->setPixmap(windowIcon().pixmap(QSize(24,24),devicePixelRatioF()));
        header->addWidget(mark,0,Qt::AlignVCenter);
        header->addWidget(pageTitle);
        header->addStretch();
        tabs=new PillTabs(accent,accentInk,mutedText);
        auto *navigation=panel("headerPill");
        navigation->setAttribute(Qt::WA_StyledBackground);
        auto *pill=new QHBoxLayout(navigation);
        pill->setContentsMargins(3,3,3,3);
        pill->addWidget(tabs);
        header->addWidget(navigation,0,Qt::AlignVCenter);
        root->addLayout(header);
        notice=panel("notice"); auto *noticeBox=new QHBoxLayout(notice); noticeBox->setContentsMargins(12,8,8,8);
        noticeText=label({},"muted"); noticeText->setWordWrap(true); noticeText->setSizePolicy(QSizePolicy::Ignored,QSizePolicy::Preferred); noticeBox->addWidget(noticeText,1);
        auto *logs=new QPushButton(QStringLiteral("Logs"));
        logs->setToolTip(QStringLiteral("Open the Mustela VPN diagnostic log."));
        connect(logs,&QPushButton::clicked,this,[this]{openLogs();});
        noticeBox->addWidget(logs,0,Qt::AlignVCenter);
        notice->setFixedHeight(52); notice->hide(); root->addWidget(notice);
        pages=new QStackedWidget;
        const auto addPage=[this](QWidget *page,const QString &name) {
            pages->addWidget(page);
            tabs->addTab(name);
        };
        addPage(connectionPage(),QStringLiteral("Connection"));
        addPage(providerPage(),QStringLiteral("VPN"));
        addPage(dnsPage(),QStringLiteral("DNS"));
        addPage(settingsPage(),QStringLiteral("Settings"));
        connect(tabs,&QTabBar::currentChanged,this,[this,pageTitle](int index) {
            pages->setCurrentIndex(index);
            pageTitle->setText(index==1?QStringLiteral("VPN Settings"):
                index==2?QStringLiteral("DNS Settings"):
                index==3?QStringLiteral("Settings"):QStringLiteral("Mustela VPN"));
            if (index==1) refreshRegions();
        });
        root->addWidget(pages,1);
        for (auto *widget : findChildren<QWidget *>()) widget->setFocusPolicy(Qt::NoFocus);
        auto *trayMenu=new QMenu(this); trayMenu->addAction(QStringLiteral("Open Mustela VPN"),this,[this]{showNormal(); raise(); activateWindow(); poll();});
        trayAction=trayMenu->addAction(QStringLiteral("Connect"),this,[this]{toggleVpn();}); trayMenu->addSeparator();
        trayMenu->addAction(QStringLiteral("Open logs"),this,[this]{openLogs();});
        trayMenu->addAction(QStringLiteral("Quit"),qApp,&QApplication::quit);
        tray=new QSystemTrayIcon(windowIcon(),this); tray->setContextMenu(trayMenu);
        connect(tray,&QSystemTrayIcon::activated,this,[this](QSystemTrayIcon::ActivationReason why){
            if (why==QSystemTrayIcon::Trigger) { if(isVisible()) hide(); else {showNormal(); raise(); activateWindow(); poll();} }
        });
        if (!smoke && QSystemTrayIcon::isSystemTrayAvailable()) tray->show();
        qApp->installEventFilter(this);
        selectedProvider=settings.value(QStringLiteral("provider"),defaultProvider()).toString();
        if (!vpnCards.contains(selectedProvider) || vpnCards.value(selectedProvider)->isHidden()) selectedProvider=defaultProvider();
        selectProvider(selectedProvider);
        autoConnectPending=!smoke && settings.value(QStringLiteral("autoConnect"),false).toBool();
        jobs.setMaxThreadCount(2);
        connect(&timer,&QTimer::timeout,this,[this]{poll();});
        if (!smoke) { timer.start(5000); QTimer::singleShot(0,this,[this]{
            run(QStringLiteral("startup"),{},{});
            refreshRegions();
        });
            auto *updateTimer=new QTimer(this);
            updateTimer->setInterval(60000);
            connect(updateTimer,&QTimer::timeout,this,[this]{autoUpdateTick();});
            updateTimer->start();
            QTimer::singleShot(15000,this,[this]{autoUpdateTick();});
        }
        render();
    }
    ~Window() override {
        qApp->removeEventFilter(this);
        // A worker can still post its result to this window while the event loop is exiting.
        jobs.waitForDone();
    }
    bool smokeTest() {
        if (dnsSelection()!=QStringLiteral("quad9-h3-fallback") ||
            minimumSize()!=QSize(548,450) || maximumSize()!=minimumSize()) return false;
        auto *settingsPage=pages->widget(3);
        for (const auto *name : {"Auto update","Close to tray"}) {
            const auto controls=settingsPage->findChildren<QAbstractButton *>();
            if (std::none_of(controls.cbegin(),controls.cend(),[name](QAbstractButton *button){
                return button->accessibleName()==QLatin1String(name) && button->isChecked();
            })) return false;
        }
        if (tabs->tabText(3)!=QStringLiteral("Settings") ||
                !settingsPage->isAncestorOf(offlineLock) || !settingsPage->isAncestorOf(torSetup)) return false;
        for (auto *button : settingsPage->findChildren<QAbstractButton *>()) {
            if (!button->isCheckable() || button->isChecked()) continue;
            const auto picture=button->grab().toImage();
            const auto scale=picture.devicePixelRatio();
            if (picture.isNull() || picture.pixelColor(qRound(14*scale),qRound(14*scale))==
                    picture.pixelColor(qRound(34*scale),qRound(14*scale))) {
                qCritical()<<"An unchecked Settings switch was not visible";
                return false;
            }
        }
        // Include the Proton setup panel and the missing-profile state in the layout check.
        latest.insert(QStringLiteral("proton"), QJsonObject{{"state","needs_setup"}});
        initialized=true;
        selectProvider(QStringLiteral("proton"));
        if (!power->property("profileMissing").toBool() || profileNotice->isHidden() ||
                stateLabel->text()!=QStringLiteral("Disconnected")) return false;
        dnsProvider=QStringLiteral("quad9");
        vpnState=QStringLiteral("connected");
        render();
        for (auto *card : dnsChoices) {
            if (card->choice->isEnabled()) return false;
        }
        if (dnsMode->isEnabled() || dnsFallback->isEnabled() ||
                !offlineLock->isEnabled() || stateLabel->text()!=QStringLiteral("Applying DNS…")) return false;
        dnsSetup=DnsSetup::Confirmed;
        render();
        if (stateLabel->text()!=QStringLiteral("Connected")) return false;
        dnsSetup=DnsSetup::Failed;
        render();
        if (stateLabel->text()!=QStringLiteral("VPN active") ||
                power->property("phase").toString()!=QStringLiteral("online")) return false;
        vpnState=QStringLiteral("needs_setup");
        dnsSetup=DnsSetup::Pending;
        dnsProvider=QStringLiteral("default");
        render();
        if (!dnsOptions->isHidden() || dnsChoices.size()!=3) return false;
        dnsProvider=QStringLiteral("quad9");
        render();
        if (dnsOptions->isHidden() || dnsMode->count()!=2 ||
                !dnsMode->isEnabled() || !dnsFallback->isEnabled() || !offlineLock->isEnabled()) return false;
        for (auto *card : dnsChoices) {
            if (!card->choice->isEnabled()) return false;
        }
        dnsState.insert(QStringLiteral("global_route"),true);
        render();
        if (endpoint->text()!=QStringLiteral("Proton VPN • Quad9") ||
                endpoint->toolTip()!=QStringLiteral("Active resolver: System DNS")) return false;
        dnsState=QJsonObject{{"running",true},{"selected",true},{"mode",QStringLiteral("adguard-doq")}};
        dnsProvider=QStringLiteral("adguard");
        render();
        if (endpoint->text()!=QStringLiteral("Proton VPN • AdGuard DNS") ||
                endpoint->toolTip()!=QStringLiteral("Active resolver: AdGuard DNS")) return false;
        for (auto *widget : pages->findChildren<QWidget *>()) {
            if (widget->focusPolicy()!=Qt::NoFocus) return false;
        }
        dnsState={};
        intent=Intent::Connect;
        render();
        if (power->property("phase").toString()!=QStringLiteral("connecting")) return false;
        operationBusy=true;
        render();
        if (!power->isEnabled() || power->accessibleName()!=QStringLiteral("Cancel connection")) return false;
        power->click();
        if (!cancelling || power->isEnabled() || stateLabel->text()!=QStringLiteral("Cancelling…")) return false;
        invoke(QStringLiteral("reset_cancel"));
        cancelling=false;
        operationBusy=false;
        intent=Intent::None;
        render();
        // Exercise each fixed-size page, including encrypted DNS options and the error banner.
        for(bool warning : {false,true}) {
            noticeText->setText(QStringLiteral("A connection error appears here. Full details are available in the log."));
            notice->setVisible(warning);
            for(int index=0;index<tabs->count();++index) {
                tabs->setCurrentIndex(index); layout()->activate();
                QApplication::processEvents();
                auto *page=pages->widget(index);
                if (pages->currentWidget()!=page) return false;
                for(auto *child : page->findChildren<QWidget *>()) {
                    if(!child->isVisibleTo(page) || child->isWindow()) continue;
                    const QRect bounds(child->mapTo(page,QPoint()),child->size());
                    if(!page->rect().contains(bounds)) {
                        qCritical()<<"Page overflow:"<<index<<child->metaObject()->className()<<child->objectName()<<bounds<<page->rect();
                        return false;
                    }
                }
            }
        }
        tabs->setCurrentIndex(2);
        dnsMode->showPopup();
        QApplication::processEvents();
        auto *dnsPopup=dnsMode->findChild<QMenu *>(QStringLiteral("comboPopup"));
        if (!dnsPopup || !dnsPopup->isVisible() || dnsPopup->actions().size()!=dnsMode->count()) {
            qCritical()<<"DNS dropdown did not open its selection menu";
            return false;
        }
        const int alternate=(dnsMode->currentIndex()+1)%dnsMode->count();
        dnsPopup->actions().at(alternate)->trigger();
        dnsMode->hidePopup();
        if (dnsMode->currentIndex()!=alternate) return false;
        tabs->setCurrentIndex(3);
        QApplication::processEvents();
        const auto activeTab=tabs->tabRect(tabs->currentIndex());
        const auto navigation=tabs->grab().toImage();
        const auto dpr=navigation.devicePixelRatio();
        const auto tabPixel=[&](int x,int y){
            return navigation.pixelColor(qRound((activeTab.left()+x)*dpr),qRound((activeTab.top()+y)*dpr));
        };
        if (navigation.isNull() || tabPixel(5,activeTab.height()/2)!=accent || tabPixel(2,1)==accent) {
            qCritical()<<"Selected navigation tab did not render as a pill";
            return false;
        }
        const auto *tagLabel=dnsChoices.value(QStringLiteral("quad9"))->findChild<QLabel *>(QStringLiteral("providerTitle"));
        if (!tagLabel || !tagLabel->text().contains(QStringLiteral("color:")+mutedText.name())) {
            qCritical()<<"The provider tags did not use the muted theme text color";
            return false;
        }
        // The paint path must provide an outline even for an unselected DNS card.
        dnsChoices.value(QStringLiteral("quad9"))->choice->setChecked(true);
        for (const auto &id : {QStringLiteral("quad9"),QStringLiteral("adguard"),QStringLiteral("default")}) {
            auto *button=dnsChoices.value(id)->choice;
            if (button->isChecked()) continue;
            const auto outline=button->parentWidget()->grab().toImage();
            if (outline.isNull()) return false;
            const auto x=outline.width()/2;
            if (outline.pixelColor(x,0)==outline.pixelColor(x,qRound(outline.devicePixelRatio()))) return false;
        }
        qInfo()<<"Fixed-window page layout smoke passed"; return true;
    }
protected:
    bool eventFilter(QObject *object,QEvent *event) override {
        auto *widget=qobject_cast<QWidget *>(object);
        if (!widget || widget->window()!=this) return QWidget::eventFilter(object,event);
        switch (event->type()) {
        case QEvent::MouseButtonPress: {
            const auto *mouse=static_cast<QMouseEvent *>(event);
            if (mouse->button()!=Qt::LeftButton) break;
            dragWidget=widget;
            dragStart=mouse->globalPosition().toPoint();
            dragOffset=dragStart-frameGeometry().topLeft();
            dragging=false;
            // Defer opening dropdowns until release so they can start a drag too.
            deferredCombo=qobject_cast<QComboBox *>(widget);
            if (deferredCombo) return true;
            break;
        }
        case QEvent::MouseMove: {
            const auto *mouse=static_cast<QMouseEvent *>(event);
            if (!dragWidget || !(mouse->buttons() & Qt::LeftButton)) break;
            const QPoint position=mouse->globalPosition().toPoint();
            if (!dragging && (position-dragStart).manhattanLength()>=QApplication::startDragDistance()) {
                const bool nativeMove=windowHandle() && windowHandle()->startSystemMove();
                if (!nativeMove && QGuiApplication::platformName()!=QStringLiteral("xcb")) break;
                dragging=true;
                manualDrag=!nativeMove;
                if (auto *button=qobject_cast<QAbstractButton *>(dragWidget.data())) button->setDown(false);
            }
            if (!dragging) break;
            if (manualDrag) move(position-dragOffset);
            return true;
        }
        case QEvent::MouseButtonRelease: {
            const auto *mouse=static_cast<QMouseEvent *>(event);
            if (mouse->button()!=Qt::LeftButton) break;
            dragWidget.clear();
            if (dragging) {
                dragging=false;
                deferredCombo.clear();
                return true;
            }
            if (deferredCombo) {
                auto combo=deferredCombo;
                deferredCombo.clear();
                if (widget==combo.data() && combo->rect().contains(mouse->position().toPoint())) combo->showPopup();
                return true;
            }
            break;
        }
        default: break;
        }
        return QWidget::eventFilter(object,event);
    }
    void closeEvent(QCloseEvent *event) override {
        if (settings.value(QStringLiteral("closeToTray"),true).toBool() && tray->isVisible()) {
            hide(); event->ignore();
        } else event->accept();
    }
private:
    enum class Intent { None, Connect, Disconnect };
    enum class DnsSetup { Pending, Confirmed, Failed };
    QSettings settings;
    QString logPath, selectedProvider=QStringLiteral("riseup"), vpnState=QStringLiteral("unknown");
    QJsonObject latest, dnsState;
    bool operationBusy=false, polling=false, initialized=false, cancelling=false;
    bool autoConnectPending=false, firewallArmed=false;
    DnsSetup dnsSetup=DnsSetup::Pending;
    quint64 generation=0;
    Intent intent=Intent::None;
    QTimer timer;
    QElapsedTimer updateChecked;
    QPushButton *updates=nullptr;
    QString pendingUpdate;
    QPointer<QWidget> dragWidget;
    QPointer<QComboBox> deferredCombo;
    QPoint dragStart, dragOffset;
    bool dragging=false, manualDrag=false;

#ifdef _WIN32
    bool updating=false;
    void installUpdate(const QString &release) {
        updating=true;
        auto *progress=new QDialog(this);
        setupDialog(*progress,QStringLiteral("Updating Mustela VPN"),
            QStringLiteral("Downloading Mustela VPN %1…").arg(release.mid(1)),false);
        progress->setWindowModality(Qt::WindowModal);
        progress->setWindowFlag(Qt::WindowCloseButtonHint,false);
        progress->show();
        background([release]{return invoke(QStringLiteral("download_update"),release);},[this,progress](const QJsonObject &reply){
            progress->deleteLater();
            updating=false;
            const auto path=QDir::toNativeSeparators(reply.value(QStringLiteral("path")).toString());
            if (!reply.value(QStringLiteral("ok")).toBool() || path.isEmpty()) {
                error(reply.value(QStringLiteral("message")).toString(QStringLiteral("The update could not be downloaded.")));
                return;
            }
            // ShellExecute shows the administrator prompt the installer needs;
            // CreateProcess would refuse an executable that requires elevation.
            const auto result=reinterpret_cast<quintptr>(ShellExecuteW(nullptr,L"open",reinterpret_cast<LPCWSTR>(path.utf16()),
                L"/SILENT",nullptr,SW_SHOWNORMAL));
            if (result<=32) {
                error(QStringLiteral("The update was downloaded but not started. Approve the administrator prompt to install it."));
                return;
            }
            qApp->quit();
        });
    }
#endif
    QThreadPool jobs;
    QTabBar *tabs=nullptr;
    QStackedWidget *pages=nullptr;
    QColor accent, accentInk, cardBorder, mutedText;
    QMap<QString,ProviderCard *> vpnCards;
    QPushButton *power=nullptr;
    QComboBox *region=nullptr, *protocol=nullptr;
    QElapsedTimer regionsRefreshed;
    QString regionsProtocol, regionsRequested;
    QComboBox *dnsMode=nullptr;
    QMap<QString,ProviderCard *> dnsChoices;
    QString dnsProvider;
    bool choosingProfile=false, enrollingWarp=false;
    QStackedWidget *vpnOptions=nullptr;
    QLabel *stateLabel=nullptr, *endpoint=nullptr, *location=nullptr, *profileNotice=nullptr;
    QLabel *noticeText=nullptr;
    QFrame *notice=nullptr;
    Switch *dnsFallback=nullptr, *offlineLock=nullptr, *torSetup=nullptr;
    QWidget *dnsOptions=nullptr;
    QAction *trayAction=nullptr, *wireguardSetupAction=nullptr;
    QSystemTrayIcon *tray=nullptr;
    QLabel *protonInstructions=nullptr;
    QPushButton *protonImport=nullptr;
    static QUrl privacyPolicy(const QString &provider) {
        static const QHash<QString,QUrl> policies{
            {QStringLiteral("riseup"),QUrl(QStringLiteral("https://riseup.net/en/about-us/policy/privacy-policy"))},
            {QStringLiteral("warp"),QUrl(QStringLiteral("https://developers.cloudflare.com/warp-client/privacy/"))},
            {QStringLiteral("proton"),QUrl(QStringLiteral("https://protonvpn.com/privacy-policy"))},
            {QStringLiteral("quad9"),QUrl(QStringLiteral("https://quad9.net/privacy/policy/"))},
            {QStringLiteral("adguard"),QUrl(QStringLiteral("https://adguard-dns.io/en/privacy.html"))}
        };
        return policies.value(provider);
    }
#ifdef _WIN32
    // Windows starts per-user login items from the Run key.
    static QSettings &runKey() {
        static QSettings key(QStringLiteral("HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run"),QSettings::NativeFormat);
        return key;
    }
    QString loginEntry() const { return QStringLiteral("MustelaVPN"); }
    bool startsAtLogin() const {
        // Builds released as RustVPN used that entry, for an executable an upgrade removes.
        auto &key=runKey();
        if (key.contains(QStringLiteral("RustVPN"))) {
            key.remove(QStringLiteral("RustVPN"));
            key.setValue(loginEntry(),QStringLiteral("\"%1\" --tray").arg(QDir::toNativeSeparators(QCoreApplication::applicationFilePath())));
            key.sync();
        }
        return key.contains(loginEntry());
    }
    bool setStartAtLogin(bool enabled) {
        auto &key=runKey();
        if (!enabled) key.remove(loginEntry());
        else key.setValue(loginEntry(),QStringLiteral("\"%1\" --tray").arg(QDir::toNativeSeparators(QCoreApplication::applicationFilePath())));
        key.sync();
        return key.status()==QSettings::NoError;
    }
#else
    QString loginEntry() const {
        return QDir(QStandardPaths::writableLocation(QStandardPaths::GenericConfigLocation))
            .filePath(QStringLiteral("autostart/mustela-login.desktop"));
    }
    bool startsAtLogin() const { return QFileInfo::exists(loginEntry()); }
    bool setStartAtLogin(bool enabled) {
        const auto path=loginEntry();
        if (!enabled) return !QFileInfo::exists(path) || QFile::remove(path);
        const auto executable=appImage().isEmpty()?QCoreApplication::applicationFilePath():installedLauncher();
        if (executable.contains(QLatin1Char('\n')) || executable.contains(QLatin1Char('\r')) ||
            !QDir().mkpath(QFileInfo(path).absolutePath())) return false;
        QString quoted;
        for (const auto ch : executable) {
            if (ch==QLatin1Char('\\')) quoted+=QStringLiteral("\\\\\\\\");
            else if (ch==QLatin1Char('%')) quoted+=QStringLiteral("%%");
            else {
                if (QStringLiteral("\"$`").contains(ch)) quoted+=QStringLiteral("\\\\");
                quoted+=ch;
            }
        }
        const auto content=QStringLiteral("[Desktop Entry]\nType=Application\nName=Mustela VPN\nExec=\"%1\" --tray\n").arg(quoted).toUtf8();
        QSaveFile file(path);
        return file.open(QIODevice::WriteOnly) && file.write(content)==content.size() && file.commit();
    }
#endif
    QWidget *connectionPage() {
        auto *page=new QWidget; auto *box=new QVBoxLayout(page); box->setContentsMargins(0,12,0,0); box->setSpacing(14);
        auto *cardBox=new QVBoxLayout;
        cardBox->setContentsMargins(12,8,12,8);
        cardBox->setSpacing(6);
        cardBox->addStretch();
        power=new QPushButton; power->setObjectName(QStringLiteral("power")); power->setFixedSize(108,108);
        power->setIconSize({46,46}); power->setCursor(Qt::PointingHandCursor); cardBox->addWidget(power,0,Qt::AlignHCenter);
        connect(power,&QPushButton::clicked,this,[this]{toggleVpn();});
        power->setContextMenuPolicy(Qt::ActionsContextMenu);
        wireguardSetupAction=new QAction(QStringLiteral("WireGuard setup…"),power);
        power->addAction(wireguardSetupAction);
        connect(wireguardSetupAction,&QAction::triggered,this,[this]{chooseWireGuardProfile();});
        cardBox->addSpacing(14);
        stateLabel=label(QStringLiteral("Checking…"),"state"); cardBox->addWidget(stateLabel,0,Qt::AlignHCenter);
        endpoint=label({},"muted"); cardBox->addWidget(endpoint,0,Qt::AlignHCenter);
        location=label({},"muted"); location->hide(); cardBox->addWidget(location,0,Qt::AlignHCenter);
        profileNotice=label(QStringLiteral("WireGuard Profile Missing"),"profileNotice");
        profileNotice->hide();
        cardBox->addWidget(profileNotice,0,Qt::AlignHCenter);
        cardBox->addStretch(); box->addLayout(cardBox,1);
        return page;
    }
    QWidget *providerPage() {
        auto *page=new QWidget;
        auto *box=providerLayout(page);
        auto *group=new QButtonGroup(page);
        const auto add=[&](const QString &id, const QString &title, const QIcon &icon, const QStringList &tags) {
            auto *card=new ProviderCard(title,icon,tags,privacyPolicy(id),accent,cardBorder,mutedText);
            vpnCards.insert(id,card);
            group->addButton(card->choice);
            box->addWidget(card);
            connect(card->choice,&QPushButton::clicked,this,[this,id]{selectProvider(id);});
        };
        add(QStringLiteral("riseup"),QStringLiteral("Riseup VPN"),brand("riseup"),
            {QStringLiteral("Open Source"),QStringLiteral("No Logs")});
        add(QStringLiteral("warp"),QStringLiteral("Cloudflare WARP"),brand("warp"),
            {QStringLiteral("Closed Source"),QStringLiteral("Minimal Logs")});
        add(QStringLiteral("proton"),QStringLiteral("Proton VPN"),brand("proton"),
            {QStringLiteral("Open Source"),QStringLiteral("No Logs")});
        vpnOptions=new QStackedWidget;
        auto *riseupOptions=new QWidget;
        auto *rows=settingsLayout(riseupOptions);
        const auto addOption=[&](const QString &name) {
            auto *row=new QHBoxLayout;
            row->addWidget(label(name,"settingsLabel"));
            row->addStretch();
            auto *combo=new RoundedCombo;
            combo->setAccessibleName(name);
            combo->setFixedSize(180,32);
            row->addWidget(combo);
            rows->addLayout(row);
            return combo;
        };
        region=addOption(QStringLiteral("VPN region"));
        region->setToolTip(QStringLiteral("Choose a Riseup gateway region, or let Mustela VPN rank the available gateways."));
        protocol=addOption(QStringLiteral("VPN protocol"));
        protocol->setToolTip(QStringLiteral("Choose TCP for networks that block UDP."));
        vpnOptions->addWidget(riseupOptions);
        region->addItem(QStringLiteral("Automatic"),QStringLiteral("auto"));
        protocol->addItem(QStringLiteral("OpenVPN UDP"),QStringLiteral("udp"));
        protocol->addItem(QStringLiteral("OpenVPN TCP"),QStringLiteral("tcp"));
        region->setCurrentIndex(qMax(0,region->findData(settings.value(QStringLiteral("region")))));
        protocol->setCurrentIndex(qMax(0,protocol->findData(settings.value(QStringLiteral("riseupProtocol")))));
        connect(region,&QComboBox::currentIndexChanged,this,[this]{
            settings.setValue(QStringLiteral("region"),region->currentData()); render();
        });
        connect(protocol,&QComboBox::currentIndexChanged,this,[this]{
            settings.setValue(QStringLiteral("riseupProtocol"),protocol->currentData());
            refreshRegions(); render();
        });
        auto *warpOptions=new QWidget;
        rows=settingsLayout(warpOptions);
        warpProtocol=addOption(QStringLiteral("VPN protocol"));
        warpProtocol->addItems({QStringLiteral("WireGuard"),QStringLiteral("MASQUE")});
        warpProtocol->setCurrentIndex(settings.value(QStringLiteral("warpMasque"),false).toBool()?1:0);
        connect(warpProtocol,&QComboBox::currentIndexChanged,this,[this](int index){
            settings.setValue(QStringLiteral("warpMasque"),index==1); render();
        });
        vpnOptions->addWidget(warpOptions);
        auto *protonOptions=new QWidget;
        auto *protonRows=settingsLayout(protonOptions);
        protonInstructions=label(QStringLiteral(MUSTELA_PROTON_HINT));
        protonInstructions->setWordWrap(true);
        protonRows->addWidget(protonInstructions);
        auto *protonActions=new QHBoxLayout;
        protonImport=new QPushButton(QStringLiteral("Import profile…"));
        connect(protonImport,&QPushButton::clicked,this,[this]{chooseWireGuardProfile();});
        protonActions->addWidget(protonImport);
        auto *link=new QPushButton(QStringLiteral("Generate profile ↗"));
        protonActions->addWidget(link);
        protonActions->addStretch();
        protonRows->addLayout(protonActions);
        connect(link,&QPushButton::clicked,this,[this]{
            if (!QDesktopServices::openUrl(QUrl(QStringLiteral("https://account.protonvpn.com/downloads#wireguard"))))
                error(QStringLiteral("Could not open the Proton account page."));
        });
        vpnOptions->addWidget(protonOptions);
        box->addWidget(vpnOptions);
        box->addStretch();
        return page;
    }

    QWidget *settingsPage() {
        auto *page=new QWidget;
        auto *layout=providerLayout(page);
        auto *options=new QWidget(page);
        auto *rows=settingsLayout(options);
        rows->setContentsMargins(0,0,0,0);
        const auto addToggle=[&](const QString &name,const QString &tip,bool checked) {
            auto *row=new QHBoxLayout;
            row->addWidget(label(name,"settingsLabel"));
            row->addStretch();
            auto *toggle=new Switch(name);
            toggle->setChecked(checked);
            toggle->setToolTip(tip);
            row->addWidget(toggle);
            rows->addLayout(row);
            return toggle;
        };
        offlineLock=addToggle(QStringLiteral("Kill switch"),
            QStringLiteral("Block internet access even after disconnecting and at startup. Set up provider credentials first."),false);
        connect(offlineLock,&QAbstractButton::clicked,this,[this](bool enabled){
            offlineLock->setChecked(!enabled);
            if(enabled && selectedProvider==QStringLiteral("warp") && !acceptWarpTerms()) return;
            run(enabled?QStringLiteral("lock_on"):QStringLiteral("lock_off"),selectedProvider,connectionOptions());
        });
        torSetup=addToggle(QStringLiteral("Use Tor for setup"),
            QStringLiteral("Use Tor for provider setup and update checks while the kill switch blocks traffic. When off, Mustela VPN makes those setup requests directly."),true);
        connect(torSetup,&QAbstractButton::clicked,this,[this](bool enabled){
            torSetup->setChecked(!enabled);
            run(enabled?QStringLiteral("tor_setup_on"):QStringLiteral("tor_setup_off"),{},{});
        });
        auto *autoConnect=addToggle(QStringLiteral("Auto-connect"),
            QStringLiteral("Connect to the selected VPN when Mustela VPN starts."),settings.value(QStringLiteral("autoConnect"),false).toBool());
        connect(autoConnect,&QAbstractButton::clicked,this,[this](bool enabled) {
            settings.setValue(QStringLiteral("autoConnect"),enabled);
            if (!enabled) autoConnectPending=false;
        });
        auto *autoStart=addToggle(QStringLiteral("Start at login"),
            QStringLiteral("Start Mustela VPN in the system tray when you log in."),startsAtLogin());
        connect(autoStart,&QAbstractButton::clicked,this,[this,autoStart](bool enabled) {
            if (setStartAtLogin(enabled)) return;
            autoStart->setChecked(!enabled);
            error(QStringLiteral("Could not update the Mustela VPN autostart entry."));
        });
        auto *autoUpdate=addToggle(QStringLiteral("Auto update"),
#ifdef _WIN32
            QStringLiteral("Check for new versions automatically and offer to install them. Administrator approval is still required."),
#else
            QStringLiteral("Automatically check for and install AppImage updates when disconnected. Administrator approval is still required."),
#endif
            settings.value(QStringLiteral("autoUpdate"),true).toBool());
        connect(autoUpdate,&QAbstractButton::clicked,this,[this](bool enabled){
            settings.setValue(QStringLiteral("autoUpdate"),enabled);
            if (enabled) {
                updateChecked.invalidate();
                QTimer::singleShot(0,this,[this]{autoUpdateTick();});
            } else pendingUpdate.clear();
        });
        auto *closeToTray=addToggle(QStringLiteral("Close to tray"),
            QStringLiteral("Keep Mustela VPN in the system tray when the window is closed."),
            settings.value(QStringLiteral("closeToTray"),true).toBool());
        connect(closeToTray,&QAbstractButton::clicked,this,[this](bool enabled){
            settings.setValue(QStringLiteral("closeToTray"),enabled);
        });
        layout->addWidget(options);
        auto *versionRow=new QHBoxLayout;
        versionRow->addWidget(label(QStringLiteral("Mustela VPN %1").arg(QCoreApplication::applicationVersion()),"settingsLabel"));
        versionRow->addStretch();
        updates=new QPushButton(QStringLiteral("Check for updates"));
        versionRow->addWidget(updates);
        layout->addLayout(versionRow);
        connect(updates,&QPushButton::clicked,this,[this]{checkUpdates(true);});
        layout->addStretch();
        return page;
    }

    bool canInstallUpdate() const {
        return initialized && !operationBusy && !choosingProfile && vpnState!=QStringLiteral("unknown") &&
            !active(vpnState) && !firewallArmed && !offlineLock->isChecked();
    }
    void autoUpdateTick() {
#ifdef _WIN32
        // Windows asks before each update, so it checks whether or not a VPN is connected.
        if (!settings.value(QStringLiteral("autoUpdate"),true).toBool() || updating || !updates->isEnabled()) return;
        if (!updateChecked.isValid() || updateChecked.hasExpired(6*60*60*1000)) checkUpdates(false);
        return;
#endif
        if (!settings.value(QStringLiteral("autoUpdate"),true).toBool() || appImage().isEmpty() ||
                !canInstallUpdate() || !updates->isEnabled()) return;
        if (!pendingUpdate.isEmpty()) {
            const auto release=std::exchange(pendingUpdate,QString());
            applyUpdate(release);
        } else if (!updateChecked.isValid() || updateChecked.hasExpired(6*60*60*1000)) {
            checkUpdates(false);
        }
    }
    void checkUpdates(bool manual) {
        updateChecked.start();
        updates->setEnabled(false);
        updates->setText(QStringLiteral("Checking…"));
        background([]{return invoke(QStringLiteral("check_updates"));},[this,manual](const QJsonObject &reply){
            updates->setEnabled(true);
            updates->setText(QStringLiteral("Check for updates"));
            const auto release=reply.value(QStringLiteral("mustela")).toString();
            const QRegularExpression tag(QStringLiteral(R"(^v[0-9]{1,9}\.[0-9]{1,9}\.[0-9]{1,9}$)"));
            if (!tag.match(release).hasMatch()) {
                if (manual) error(QStringLiteral("The release check is unavailable."));
                return;
            }
            if (QVersionNumber::fromString(release.mid(1))<=QVersionNumber::fromString(QCoreApplication::applicationVersion())) {
                if (manual) prompt(this,QStringLiteral("Up to date"),QStringLiteral("You’re running the latest version of Mustela VPN."));
                return;
            }
#ifdef _WIN32
            // Asked automatically once per release; Check for updates always asks.
            if (updating || (!manual && settings.value(QStringLiteral("declinedUpdate")).toString()==release)) return;
            if (!prompt(this,QStringLiteral("Update available"),
                QStringLiteral("Mustela VPN %1 is available. You have %2.\n\nDownload and install it now? "
                    "The VPN disconnects while it updates.").arg(release.mid(1),QCoreApplication::applicationVersion()),
                QStringLiteral("Update"))) {
                settings.setValue(QStringLiteral("declinedUpdate"),release);
                return;
            }
            installUpdate(release);
            return;
#endif
            if (!manual) {
                if (settings.value(QStringLiteral("autoUpdate"),true).toBool()) {
                    pendingUpdate=release;
                    QTimer::singleShot(0,this,[this]{autoUpdateTick();});
                }
                return;
            }
            if (appImage().isEmpty()) {
                QDesktopServices::openUrl(QUrl(QStringLiteral("https://github.com/" MUSTELA_RELEASE_REPOSITORY
                    "/releases/tag/")+release));
                return;
            }
            if (!canInstallUpdate()) {
                error(QStringLiteral("Disconnect and turn off the kill switch before updating the service."));
                return;
            }
            if (prompt(this,QStringLiteral("Update available"),
                QStringLiteral("Install %1 and restart Mustela VPN.").arg(release),QStringLiteral("Install update")))
                applyUpdate(release);
        });
    }
    void applyUpdate(const QString &release) {
        if (!canInstallUpdate()) return;
        pendingUpdate.clear();
        operationBusy=true;
        updates->setEnabled(false);
        updates->setText(QStringLiteral("Installing…"));
        render();
        if (installAppImage(this,appImage(),{QStringLiteral("--update-gui"),release})) {
            qApp->setProperty("restartInstalled",true);
            qApp->quit();
            return;
        }
        operationBusy=false;
        updates->setEnabled(true);
        updates->setText(QStringLiteral("Check for updates"));
        render();
    }

    QWidget *dnsPage() {
        auto *page=new QWidget;
        auto *box=providerLayout(page);
        dnsProvider=settings.value(QStringLiteral("dnsProfile"),QStringLiteral("quad9")).toString();
        if (!QStringList{QStringLiteral("default"),QStringLiteral("quad9"),QStringLiteral("adguard")}.contains(dnsProvider))
            dnsProvider=QStringLiteral("quad9");
        auto *dnsCards=new QButtonGroup(page);
        const auto add=[&](const QString &id,const QString &name,const QIcon &icon,const QStringList &tags) {
            auto *card=new ProviderCard(name,icon,tags,privacyPolicy(id),accent,cardBorder,mutedText);
            dnsCards->addButton(card->choice);
            dnsChoices.insert(id,card);
            card->choice->setChecked(dnsProvider==id);
            box->addWidget(card);
            connect(card->choice,&QPushButton::clicked,this,[this,id]{selectDns(id);});
        };
        add(QStringLiteral("quad9"),QStringLiteral("Quad9"),brand("quad9"),{QStringLiteral("Malware Filtering"),QStringLiteral("No Logs")});
        add(QStringLiteral("adguard"),QStringLiteral("AdGuard DNS"),brand("adguard"),{QStringLiteral("Ad Blocking"),QStringLiteral("Minimal Logs")});
        add(QStringLiteral("default"),QStringLiteral("VPN Default"),icons::get(icons::Shield),{});
        dnsChoices.value(QStringLiteral("default"))->choice->setToolTip(QStringLiteral("Use DNS from the VPN profile."));
        dnsChoices.value(QStringLiteral("quad9"))->choice->setToolTip(QStringLiteral("Use Quad9’s encrypted resolver on the Mustela VPN connection."));
        dnsChoices.value(QStringLiteral("adguard"))->choice->setToolTip(QStringLiteral("Use AdGuard’s encrypted resolver on the Mustela VPN connection."));

        dnsOptions=new QWidget;
        auto *rows=settingsLayout(dnsOptions);
        auto *row=new QHBoxLayout;
        row->addWidget(label(QStringLiteral("DNS protocol"),"settingsLabel"));
        row->addStretch();
        dnsMode=new RoundedCombo;
        dnsMode->setFixedSize(180,32);
        dnsMode->setAccessibleName(QStringLiteral("Encrypted DNS protocol"));
        dnsMode->setToolTip(QStringLiteral("DoH3 uses HTTP/3 over QUIC. DoQ sends DNS directly over QUIC."));
        dnsMode->addItem(QStringLiteral("DoH3"),QStringLiteral("h3"));
        dnsMode->addItem(QStringLiteral("DoQ"),QStringLiteral("doq"));
        row->addWidget(dnsMode);
        rows->addLayout(row);
        auto *fallback=new QHBoxLayout;
        fallback->addWidget(label(QStringLiteral("Enable Fallbacks"),"settingsLabel"));
        fallback->addStretch();
        dnsFallback=new Switch(QStringLiteral("Enable Fallbacks"));
        dnsFallback->setToolTip(QStringLiteral("Try encrypted DNS over HTTP/2 with the same provider if the preferred protocol fails."));
        dnsFallback->setChecked(settings.value(QStringLiteral("dnsFallback"),true).toBool());
        fallback->addWidget(dnsFallback);
        rows->addLayout(fallback);
        box->addWidget(dnsOptions);
        box->addStretch();
        dnsMode->setCurrentIndex(qMax(0,dnsMode->findData(settings.value(QStringLiteral("dnsMode"),QStringLiteral("h3")))));
        connect(dnsMode,&QComboBox::currentIndexChanged,this,[this]{
            settings.setValue(QStringLiteral("dnsMode"),dnsMode->currentData());
            render();
        });
        connect(dnsFallback,&QAbstractButton::toggled,this,[this](bool enabled){
            settings.setValue(QStringLiteral("dnsFallback"),enabled);
            render();
        });
        return page;
    }
    QString dnsSelection() const {
        return dnsProvider+QStringLiteral("-")+dnsMode->currentData().toString()+
            (dnsFallback->isChecked()?QStringLiteral("-fallback"):QString());
    }
    bool systemOwnsDns() const { return dnsState.value(QStringLiteral("global_route")).toBool(); }
    bool defaultDns() const { return dnsProvider==QStringLiteral("default"); }
    bool customDns() const { return dnsProvider==QStringLiteral("quad9") || dnsProvider==QStringLiteral("adguard"); }
    bool active(const QString &state) const { return state==QStringLiteral("connected") || state==QStringLiteral("connecting") || state==QStringLiteral("disconnecting"); }
    bool canEditDns() const {
        if (!initialized || operationBusy || intent!=Intent::None || active(vpnState)) return false;
        for (auto it=vpnCards.cbegin(); it!=vpnCards.cend(); ++it) {
            if (active(latest.value(it.key()).toObject().value(QStringLiteral("state")).toString())) return false;
        }
        return true;
    }
    bool dnsMatchesSelection() const {
        return dnsState.value(QStringLiteral("selected")).toBool() &&
            dnsState.value(QStringLiteral("mode")).toString()==dnsSelection();
    }
    bool usingMasque() const {return selectedProvider==QStringLiteral("warp") && warpProtocol->currentIndex()==1;}
    QComboBox *warpProtocol=nullptr;
    bool usingWireGuard() const { return selectedProvider!=QStringLiteral("riseup"); }
    static QString defaultProvider() {
#ifdef _WIN32
        return QStringLiteral("warp");
#else
        return QStringLiteral("riseup");
#endif
    }
    QString providerTitle() const { return vpnCards.value(selectedProvider)->choice->accessibleName(); }
    void selectProvider(const QString &id) {
        auto *card=vpnCards.value(id);
        if (!card) return;
        selectedProvider=id;
        settings.setValue(QStringLiteral("provider"),id);
        card->choice->setChecked(true);
        vpnOptions->setCurrentIndex(id==QStringLiteral("proton")?2:usingWireGuard()?1:0);
        if (initialized) {
            if (id==QStringLiteral("riseup")) refreshRegions();
            vpnState=latest.value(id).toObject().value(QStringLiteral("state")).toString(QStringLiteral("unknown"));
            render();
        }
    }
    void render() {
        if (!power || !dnsFallback || !trayAction) return;
        QString display=vpnState;
        if (intent==Intent::Connect && display!=QStringLiteral("connected")) display=QStringLiteral("connecting");
        if (intent==Intent::Disconnect && display!=QStringLiteral("disconnected")) display=QStringLiteral("disconnecting");
        const bool online=vpnState==QStringLiteral("connected") && intent!=Intent::Disconnect;
        const bool engaged=active(vpnState) || intent!=Intent::None;
        const bool ready=initialized && vpnState!=QStringLiteral("unknown") && vpnState!=QStringLiteral("unavailable");
        QString text=enrollingWarp?QStringLiteral("Registering WARP…"):
            display==QStringLiteral("connected")?(dnsSetup==DnsSetup::Failed?QStringLiteral("VPN active"):
                dnsSetup==DnsSetup::Confirmed?QStringLiteral("Connected"):QStringLiteral("Applying DNS…")):
            display==QStringLiteral("connecting")?QStringLiteral("Connecting…"):
            display==QStringLiteral("disconnecting")?QStringLiteral("Disconnecting…"):
            (display==QStringLiteral("disconnected") || display==QStringLiteral("needs_setup"))?
                (firewallArmed?QStringLiteral("Traffic blocked"):QStringLiteral("Disconnected")):
            display==QStringLiteral("unavailable")?QStringLiteral("Service unavailable"):initialized?QStringLiteral("Status unavailable"):QStringLiteral("Checking…");
        if (cancelling) text=QStringLiteral("Cancelling…");
        stateLabel->setText(text);
        stateLabel->setToolTip(online && dnsSetup==DnsSetup::Failed && systemOwnsDns()?
            QStringLiteral("The system resolver owns the default DNS route."):QString());
        const bool protonMissing=selectedProvider==QStringLiteral("proton") && display==QStringLiteral("needs_setup");
        const bool connecting=enrollingWarp || display==QStringLiteral("connecting");
        const QString phase=online?QStringLiteral("online"):connecting?QStringLiteral("connecting"):
            protonMissing?QStringLiteral("missing"):QStringLiteral("idle");
        if (power->property("phase").toString()!=phase) {
            power->setProperty("phase",phase);
            power->setProperty("profileMissing",protonMissing);
            power->style()->unpolish(power);
            power->style()->polish(power);
            power->setIcon(icons::get(icons::Power,online?accentInk:connecting?QColor("#514329"):
                protonMissing?QColor("#ffe7eb"):palette().color(QPalette::ButtonText)));
        }
        profileNotice->setVisible(protonMissing);
        const bool canCancel=operationBusy && (intent==Intent::Connect || enrollingWarp) && !cancelling;
        power->setEnabled(canCancel || (!operationBusy && ready && display!=QStringLiteral("disconnecting")));
        offlineLock->setEnabled(initialized && !operationBusy && intent==Intent::None && (online || !engaged));
        torSetup->setEnabled(initialized && !operationBusy && intent==Intent::None && !engaged);
        power->setAccessibleName(canCancel?QStringLiteral("Cancel connection"):
            engaged?QStringLiteral("Disconnect VPN"):QStringLiteral("Connect VPN"));
        power->setToolTip(protonMissing?QStringLiteral("Import a WireGuard profile in the VPN tab"):power->accessibleName());
        wireguardSetupAction->setVisible(selectedProvider==QStringLiteral("warp") && ready && !engaged);
        protonImport->setEnabled(!operationBusy && !engaged && !choosingProfile);
        const auto protonState=latest.value(QStringLiteral("proton")).toObject().value(QStringLiteral("state")).toString();
        const bool protonReady=protonState==QStringLiteral("disconnected") || active(protonState);
        protonInstructions->setText(protonReady?QStringLiteral("Generate a new profile to change Proton servers."):
            QStringLiteral(MUSTELA_PROTON_HINT));
        protonImport->setText(protonReady?QStringLiteral("Replace profile…"):QStringLiteral("Import profile…"));
        wireguardSetupAction->setEnabled(!operationBusy && !choosingProfile);
        warpProtocol->setEnabled(!operationBusy && !engaged);
        region->setEnabled(!operationBusy && !engaged && region->count()>1 && regionsProtocol==protocol->currentData().toString());
        protocol->setEnabled(!operationBusy && !engaged);
        for (auto *card : vpnCards) {
            card->choice->setEnabled(!operationBusy && !engaged);
            card->setDimmed(engaged);
        }
        const bool systemRoute=systemOwnsDns();
        const bool dnsOn=!systemRoute && dnsState.value(QStringLiteral("running")).toBool() && dnsState.value(QStringLiteral("selected")).toBool();
        const bool editable=canEditDns();
        dnsOptions->setVisible(customDns());
        dnsFallback->setEnabled(editable);
        for (auto *card : dnsChoices) {
            card->choice->setEnabled(editable);
            card->setDimmed(!editable);
        }
        dnsMode->setEnabled(editable && customDns());
        const auto mode=dnsState.value(QStringLiteral("mode")).toString();
        const auto activeDns=dnsOn?(mode.startsWith(QStringLiteral("adguard-"))?QStringLiteral("AdGuard DNS"):
            mode.startsWith(QStringLiteral("quad9-"))?QStringLiteral("Quad9"):QStringLiteral("Encrypted DNS")):
            defaultDns() && online && !systemRoute?QStringLiteral("VPN Default"):QStringLiteral("System DNS");
        const auto preferredDns=dnsChoices.value(dnsProvider)->choice->accessibleName();
        endpoint->setText(QStringLiteral("%1 • %2").arg(providerTitle(),preferredDns));
        const auto place=online?connectedLocation():QString();
        location->setText(place);
        location->setToolTip(QStringLiteral("Where your traffic leaves the VPN"));
        location->setVisible(!place.isEmpty());
        endpoint->setToolTip(defaultDns()?QStringLiteral("DNS is configured by the VPN provider."):
            dnsState.isEmpty()?QStringLiteral("Checking the active resolver"):
            QStringLiteral("Active resolver: %1").arg(activeDns));
        tray->setToolTip(QStringLiteral("Mustela VPN · ")+text); trayAction->setText(canCancel?QStringLiteral("Cancel connection"):engaged?QStringLiteral("Disconnect"):QStringLiteral("Connect")); trayAction->setEnabled(power->isEnabled());
        const int interval=intent!=Intent::None || (online && dnsSetup==DnsSetup::Pending) || activeTransition()?250:isVisible()?5000:30000;
        if(timer.interval()!=interval) timer.setInterval(interval);
    }
    // Riseup reports its gateway's city; WireGuard and MASQUE report the exit
    // country and the Cloudflare data center seen by the egress check.
    QString connectedLocation() const {
        const auto state=latest.value(selectedProvider).toObject();
        const auto city=state.value(QStringLiteral("city")).toString();
        if (!city.isEmpty()) return QStringLiteral("Location: %1").arg(city);
        const auto code=state.value(QStringLiteral("country")).toString();
        const auto territory=code.isEmpty()?QLocale::AnyTerritory:QLocale::codeToTerritory(code);
        const auto country=territory==QLocale::AnyTerritory?code:QLocale::territoryToString(territory);
        const auto colo=state.value(QStringLiteral("colo")).toString();
        if (selectedProvider==QStringLiteral("warp") && !colo.isEmpty())
            return country.isEmpty()?QStringLiteral("Location: Cloudflare %1").arg(colo):
                QStringLiteral("Location: %1 · Cloudflare %2").arg(country,colo);
        return country.isEmpty()?QString():QStringLiteral("Location: %1").arg(country);
    }
    bool activeTransition() const { return vpnState==QStringLiteral("connecting") || vpnState==QStringLiteral("disconnecting"); }
    void error(const QString &text) {
        qWarning().noquote()<<text; noticeText->setText(text.section('\n',0,0).left(150)); noticeText->setToolTip(text); notice->show();
    }
    QString connectionOptions() const {
        const auto riseupRegion=regionsProtocol==protocol->currentData().toString()?region->currentData().toString():
            settings.value(QStringLiteral("region"),QStringLiteral("auto")).toString();
        const auto transport=usingMasque()?QStringLiteral("endpoint/masque"):usingWireGuard()?QStringLiteral("endpoint/wireguard"):
            riseupRegion+QStringLiteral("/")+protocol->currentData().toString();
        return transport+QStringLiteral("/")+(defaultDns()?QStringLiteral("default"):dnsSelection())+
            ((offlineLock->isChecked())?QStringLiteral("/guard"):QString());
    }
    void commitDns(const QString &id) {
        if (!canEditDns()) return;
        dnsProvider=id;
        settings.setValue(QStringLiteral("dnsProfile"),id);
        dnsChoices.value(id)->choice->setChecked(true);
        render();
    }
    void selectDns(const QString &id) {
        if (!canEditDns()) return;
        if (id!=dnsProvider) commitDns(id);
    }
    void openLogs() {
        if(logPath.isEmpty() || !QDesktopServices::openUrl(QUrl::fromLocalFile(logPath))) error(QStringLiteral("Unable to open log file."));
    }
    template <typename Work, typename Done>
    void background(Work work, Done done) {
        jobs.start([this,work=std::move(work),done=std::move(done)] {
            QMetaObject::invokeMethod(this,[reply=work(),done] { done(reply); },Qt::QueuedConnection);
        });
    }
    void refreshRegions() {
        if (!region || !protocol || selectedProvider!=QStringLiteral("riseup")) return;
        const auto transport=protocol->currentData().toString();
        if (!regionsRequested.isEmpty() || (regionsProtocol==transport && regionsRefreshed.isValid() &&
            regionsRefreshed.elapsed()<300000)) return;
        regionsRequested=transport;
        background([transport]{return invoke(QStringLiteral("riseup_regions"),transport);},[this,transport](const QJsonObject &reply){
            regionsRequested.clear();
            if (transport!=protocol->currentData().toString()) {
                refreshRegions();
                return;
            }
            if (!reply.value(QStringLiteral("ok")).toBool()) {
                region->setToolTip(reply.value(QStringLiteral("message")).toString());
                if (regionsProtocol==transport) regionsRefreshed.restart();
                return;
            }
            {
                const QSignalBlocker blocker(region);
                const auto previous=settings.value(QStringLiteral("region")).toString();
                region->clear();
                region->addItem(QStringLiteral("Automatic"),QStringLiteral("auto"));
                int selected=0;
                for (const auto &entry:reply.value(QStringLiteral("regions")).toArray()) {
                    const auto item=entry.toObject();
                    const auto id=item.value(QStringLiteral("id")).toString();
                    region->addItem(item.value(QStringLiteral("name")).toString(),id);
                    if (id==previous)
                        selected=region->count()-1;
                }
                region->setCurrentIndex(selected);
                if (selected>0) settings.setValue(QStringLiteral("region"),region->currentData());
            }
            regionsProtocol=transport;
            regionsRefreshed.restart();
            region->setToolTip(QStringLiteral("Regions advertised by Riseup for the selected protocol."));
            render();
        });
    }
    void poll() {
        if(polling || (operationBusy && intent!=Intent::None)) return;
        if (isVisible() && tabs->currentIndex()==1) refreshRegions();
        polling=true; const auto epoch=generation;
        background([]{return invoke(QStringLiteral("snapshot"));},[this,epoch](const QJsonObject &reply){
            polling=false;
            if(epoch!=generation) { QTimer::singleShot(0,this,[this]{poll();}); return; }
            if(!reply.value(QStringLiteral("ok")).toBool()) {error(reply.value(QStringLiteral("message")).toString());return;}
            latest=reply; dnsState=reply.value(QStringLiteral("dns")).toObject();
            offlineLock->setChecked(reply.value(QStringLiteral("offline_lock")).toBool() || reply.value(QStringLiteral("firewall_armed")).toBool());
            torSetup->setChecked(reply.value(QStringLiteral("tor_setup")).toBool(true));
            firewallArmed=reply.value(QStringLiteral("firewall_armed")).toBool();
            if(!initialized) {
                if (!active(latest.value(selectedProvider).toObject().value(QStringLiteral("state")).toString())) {
                    for (auto it=vpnCards.cbegin(); it!=vpnCards.cend(); ++it) {
                        if (active(latest.value(it.key()).toObject().value(QStringLiteral("state")).toString())) {
                            selectProvider(it.key());
                            break;
                        }
                    }
                }
            }
            const auto next=reply.value(selectedProvider).toObject().value(QStringLiteral("state")).toString(QStringLiteral("unknown"));
            const bool firstOnlineSnapshot=next==QStringLiteral("connected") && vpnState!=next;
            initialized=true;
            if(next!=vpnState) qInfo().noquote()<<"VPN state:"<<selectedProvider<<next<<reply.value(selectedProvider).toObject().value(QStringLiteral("message")).toString();
            vpnState=next;
            if(next!=QStringLiteral("connected")) {
                if (intent!=Intent::Connect) dnsSetup=DnsSetup::Pending;
            } else if (defaultDns() || dnsMatchesSelection()) {
                if (dnsSetup==DnsSetup::Failed && noticeText->toolTip().startsWith(QStringLiteral("Encrypted DNS setup failed:"))) {
                    notice->hide();
                    qInfo().noquote()<<"Encrypted DNS recovered.";
                }
                dnsSetup=DnsSetup::Confirmed;
            }
            else if (dnsSetup==DnsSetup::Confirmed || firstOnlineSnapshot) dnsSetup=DnsSetup::Failed;
            render();
            if (autoConnectPending && !operationBusy && intent==Intent::None && next!=QStringLiteral("unknown")) {
                autoConnectPending=false;
                if (next==QStringLiteral("disconnected")) toggleVpn();
            }
        });
    }
    void run(const QString &action,const QString &a,const QString &b) {
        if(operationBusy) return;
        if (action==QStringLiteral("connect") || action.startsWith(QStringLiteral("warp_enroll")))
            invoke(QStringLiteral("reset_cancel"));
        operationBusy=true; ++generation; notice->hide();
        qInfo().noquote()<<"Request:"<<action<<a
            <<(action==QStringLiteral("wireguard_import")?QString():b);
        render();
        QElapsedTimer elapsed;
        elapsed.start();
        background([action,a,b]{return invoke(action,a,b);},[this,action,a,elapsed](const QJsonObject &reply){
            operationBusy=false; ++generation;
            if(action.startsWith(QStringLiteral("warp_enroll"))) enrollingWarp=false;
            const auto message=reply.value(QStringLiteral("message")).toString();
            if (cancelling) {
                cancelling=false;
                if (action==QStringLiteral("connect") && reply.value(QStringLiteral("ok")).toBool()) {
                    requestVpn(true);
                    return;
                }
                intent=Intent::None;
                qInfo().noquote()<<"Connection cancellation finished:"<<message;
                render();
                poll();
                return;
            }
            if(!reply.value(QStringLiteral("ok")).toBool()) {
                qWarning().noquote()<<action<<"failed after"<<elapsed.elapsed()<<"ms";
                intent=Intent::None;
                error(action+QStringLiteral(": ")+message);
            }
            else {
                if(action.startsWith(QStringLiteral("warp_enroll")) || (action==QStringLiteral("wireguard_import") && a==QStringLiteral("warp"))) {
                    toggleVpn(true);
                    return;
                }
                qInfo().noquote()<<action<<"succeeded in"<<elapsed.elapsed()<<"ms:"<<message;
                if(action==QStringLiteral("connect")) {
                    const auto dnsError=reply.value(QStringLiteral("dns_error")).toString();
                    dnsSetup=dnsError.isEmpty()?DnsSetup::Confirmed:DnsSetup::Failed;
                    firewallArmed=offlineLock->isChecked();
                    intent=Intent::None;
                    vpnState=QStringLiteral("connected");
                    if(!dnsError.isEmpty()) error(dnsError);
                }
                if(action==QStringLiteral("disconnect")) {
                    intent=Intent::None;
                    vpnState=QStringLiteral("disconnected");
                    latest.insert(selectedProvider,QJsonObject{{"state",vpnState}});
                    firewallArmed=offlineLock->isChecked();
                }
            }
            render(); poll();
        });
    }
    void chooseWireGuardProfile() {
        if(operationBusy || choosingProfile || !usingWireGuard() || active(vpnState)) return;
        choosingProfile=true;
        const auto path=QFileDialog::getOpenFileName(this,providerTitle()+QStringLiteral(" setup"),
            {},QStringLiteral("WireGuard profiles (*.conf)"));
        choosingProfile=false;
        if(!path.isEmpty()) run(QStringLiteral("wireguard_import"),selectedProvider,path);
    }
    bool acceptWarpTerms() {
        if(settings.value(QStringLiteral("warpConsent"),settings.value(QStringLiteral("warpMasqueConsent"),false)).toBool()) return true;
        choosingProfile=true;
        const bool accepted=prompt(this,QStringLiteral("Enable Cloudflare WARP"),
            QStringLiteral("Mustela VPN uses Cloudflare’s undocumented registration API to enroll this device for WireGuard or MASQUE. "
                           "Cloudflare may change the API without notice. Continue under the "
                           "<a href='https://www.cloudflare.com/application/terms/'>Cloudflare WARP Terms of Service</a>?"),
            QStringLiteral("Enable WARP"),true);
        choosingProfile=false;
        if(accepted) settings.setValue(QStringLiteral("warpConsent"),true);
        return accepted;
    }
    void requestVpn(bool down) {
        intent=down?Intent::Disconnect:Intent::Connect;
        dnsSetup=DnsSetup::Pending;
        run(down?QStringLiteral("disconnect"):QStringLiteral("connect"),selectedProvider,down?QString():connectionOptions());
    }
    void toggleVpn(bool profileSaved=false) {
        if (operationBusy && (intent==Intent::Connect || enrollingWarp) && !cancelling) {
            cancelling=true;
            invoke(QStringLiteral("cancel_connect"));
            render();
            return;
        }
        if(operationBusy || choosingProfile || (!profileSaved && !power->isEnabled())) return;
        autoConnectPending=false;
        const bool down=active(vpnState) || intent==Intent::Connect;
        if(!down && selectedProvider==QStringLiteral("warp") && !acceptWarpTerms()) return;
        if(!down && usingMasque()) { requestVpn(false); return; }
        if (!down && usingWireGuard() && vpnState==QStringLiteral("needs_setup") && !profileSaved) {
            if(selectedProvider==QStringLiteral("warp")) {
                enrollingWarp=true;
                run(QStringLiteral("warp_enroll"),{},{});
            }
            else tabs->setCurrentIndex(1);
            return;
        }
        requestVpn(down);
    }
};
int main(int argc,char **argv) {
#ifdef _WIN32
    // Diagnostics and CI: run one controller request as this user and print its JSON reply.
    if(argc>2 && argc<6 && !std::strcmp(argv[1],"--request")) {
        char *raw=mustela_request(argv[2],argc>3?argv[3]:"",argc>4?argv[4]:"");
        const bool ok=raw && QJsonDocument::fromJson(QByteArray(raw)).object().value(QStringLiteral("ok")).toBool();
        std::fputs(raw?raw:"null",stdout); std::fputs("\n",stdout); std::fflush(stdout);
        mustela_free(raw);
        return ok?0:1;
    }
#else
    if(geteuid()==0) {std::fputs("Run Mustela VPN as your regular user.\n",stderr);return 1;}
#endif
    QApplication app(argc,argv);
    QApplication::setWindowIcon(brand("mustela"));
    QGuiApplication::setDesktopFileName(QStringLiteral("mustela"));
    QApplication::setFont(QFontDatabase::systemFont(QFontDatabase::GeneralFont));
    QCoreApplication::setOrganizationName(QStringLiteral("Mustela VPN"));
    QCoreApplication::setApplicationName(QStringLiteral("Mustela VPN")); QCoreApplication::setApplicationVersion(QStringLiteral(MUSTELA_VERSION));
    const bool smoke=app.arguments().contains(QStringLiteral("--smoke-test"));
    std::unique_ptr<QTemporaryDir> testSettings;
    QString location;
    if (smoke) {
        QStandardPaths::setTestModeEnabled(true);
        testSettings=std::make_unique<QTemporaryDir>();
        if (!testSettings->isValid()) return 1;
        location=testSettings->path();
    } else {
        const auto data=diagnostics::dataDirectory();
        if (!diagnostics::prepareDataDirectory(data)) {
            prompt(nullptr,QStringLiteral("Couldn’t open Mustela VPN"),QStringLiteral("The Mustela VPN data directory could not be opened safely."));
            return 1;
        }
        location=QString::fromStdString(data);
    }
    QLockFile lock(location+QStringLiteral("/instance.lock"));
    if (!lock.tryLock(0)) {std::fputs("Mustela VPN is already running in the tray.\n",stderr);return 0;}
    if (!smoke) {
        const auto legacyLock=QDir(QStandardPaths::writableLocation(QStandardPaths::AppLocalDataLocation))
            .filePath(QStringLiteral("instance.lock"));
        if (QFileInfo::exists(legacyLock)) {
            QLockFile previous(legacyLock);
            if (!previous.tryLock(0)) {
                prompt(nullptr,QStringLiteral("Mustela VPN is running"),QStringLiteral("Quit the previous Mustela VPN from the tray before opening this copy."));
                return 0;
            }
        }
    }
    const auto settingsPath=location+QStringLiteral("/settings.ini");
    const auto image=qEnvironmentVariable("APPIMAGE");
    if (!smoke && !image.isEmpty()) {
        QFile serviceVersion(QStringLiteral("/run/mustela-dns-version"));
        const bool registered=QFileInfo(installedLauncher()).canonicalFilePath()==QFileInfo(image).canonicalFilePath() &&
            serviceVersion.open(QIODevice::ReadOnly) && serviceVersion.read(32).trimmed()==MUSTELA_VERSION;
        if (!registered) {
            const bool upgrade=QFileInfo::exists(installedService);
            const auto detail=upgrade?QStringLiteral("Use this AppImage in its current location and update the separate VPN service. Any active Mustela VPN connection will disconnect."):
                QStringLiteral("Use this AppImage in its current location and install the separate system service for connections, DNS, and the kill switch.");
            if (!prompt(nullptr,upgrade?QStringLiteral("Update Mustela VPN"):QStringLiteral("Set up Mustela VPN"),
                        detail,upgrade?QStringLiteral("Update"):QStringLiteral("Set up"))) return 0;
            if (!installAppImage(nullptr,image,{QStringLiteral("--install-gui"),QStringLiteral("--disconnect")})) return 1;
        }
    }
    if (!smoke) {
        QSettings previous;
        const auto previousFile=previous.fileName();
#ifdef _WIN32
        // Earlier Windows builds kept settings in the registry.
        const bool hadSettings=!previous.allKeys().isEmpty();
#else
        const bool hadSettings=QFileInfo(previousFile).isFile();
#endif
        if (hadSettings && !QFileInfo::exists(settingsPath)) {
            QSettings fresh(settingsPath,QSettings::IniFormat);
            for (const auto &key : previous.allKeys()) fresh.setValue(key,previous.value(key));
            fresh.sync();
#ifdef _WIN32
            if (fresh.status()==QSettings::NoError && QFileInfo::exists(settingsPath)) previous.clear();
#else
            if (fresh.status()==QSettings::NoError && QFileInfo::exists(settingsPath)) QFile::remove(previousFile);
#endif
            QDir().rmdir(QFileInfo(previousFile).absolutePath());
        }
        auto state=qEnvironmentVariable("XDG_STATE_HOME");
        if (!QDir::isAbsolutePath(state)) state=QDir::home().filePath(QStringLiteral(".local/state"));
        const QDir oldLogs(QDir(state).filePath(QStringLiteral("mustela")));
        for (const auto *name : {"app.log","app.log.1"}) {
            const auto old=oldLogs.filePath(QLatin1String(name));
            auto destination=QDir(location).filePath(QLatin1String(name));
            if (QFileInfo::exists(destination)) destination+=QStringLiteral(".previous");
            if (QFileInfo(old).isFile() && !QFileInfo(old).isSymLink() && !QFileInfo::exists(destination))
                QFile::rename(old,destination);
        }
        QDir().rmdir(oldLogs.absolutePath());
        const auto oldData=QStandardPaths::writableLocation(QStandardPaths::AppLocalDataLocation);
        QDir().rmdir(oldData);
        QDir().rmdir(QFileInfo(oldData).absolutePath());
    }
    const auto path=smoke?std::string():diagnostics::initialize(); qInstallMessageHandler(qtLog);
    qInfo().noquote()<<"Mustela VPN"<<QCoreApplication::applicationVersion()<<"started; PID"<<QCoreApplication::applicationPid()<<"log:"<<QString::fromStdString(path);
    Window window(QString::fromStdString(path),settingsPath,smoke);
    if(!app.arguments().contains(QStringLiteral("--tray")) || !QSystemTrayIcon::isSystemTrayAvailable()) window.show();
    if(smoke) QTimer::singleShot(0,&app,[&window]{QCoreApplication::exit(window.smokeTest()?0:1);});
    const int result=app.exec();
    qInfo()<<"Application exiting:"<<result;
    lock.unlock();
    if (app.property("restartInstalled").toBool() && !startInstalledImage()) return 1;
    return result;
}
