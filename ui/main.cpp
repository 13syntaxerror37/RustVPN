#include "../compatibility.h"
#include "diagnostics.h"
#include "icons.h"
#include <QAbstractButton>
#include <QAction>
#include <QApplication>
#include <QButtonGroup>
#include <QCloseEvent>
#include <QComboBox>
#include <QDebug>
#include <QDesktopServices>
#include <QDir>
#include <QElapsedTimer>
#include <QFrame>
#include <QFile>
#include <QFileInfo>
#include <QSaveFile>
#include <QFileDialog>
#include <QFontDatabase>
#include <QPalette>
#include <QHBoxLayout>
#include <QImage>
#include <QHash>
#include <QJsonDocument>
#include <QJsonObject>
#include <QLabel>
#include <QLockFile>
#include <QMenu>
#include <QMetaObject>
#include <QPainter>
#include <QStringList>
#include <QPushButton>
#include <QMap>
#include <QMessageBox>
#include <QSettings>
#include <QSizePolicy>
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
#include <utility>
#include <cstdio>
#include <cstring>
#include <unistd.h>
#include <memory>

extern "C" {
char *rustvpn_request(const char *, const char *, const char *);
void rustvpn_free(char *);
int rustvpn_headless();
}
static QJsonObject invoke(const QString &action, const QString &a = {}, const QString &b = {}) {
    const auto aa=action.toUtf8(), ba=a.toUtf8(), ca=b.toUtf8();
    char *raw=rustvpn_request(aa.constData(),ba.constData(),ca.constData());
    const auto doc=QJsonDocument::fromJson(raw ? QByteArray(raw) : QByteArray());
    rustvpn_free(raw);
    if (doc.isObject()) return doc.object();
    return {{"ok",false},{"message",QStringLiteral("Controller returned invalid data.")}};
}
static void qtLog(QtMsgType type, const QMessageLogContext &, const QString &text) {
    const char *level=type==QtDebugMsg ? "DEBUG" : type==QtInfoMsg ? "INFO"
        : type==QtWarningMsg ? "WARN" : type==QtCriticalMsg ? "ERROR" : "FATAL";
    diagnostics::append(level,text.toUtf8().toStdString());
}
extern "C" void rustvpn_log_backend(const char *level, const char *message) noexcept {
    try { if (level && message) diagnostics::append(level,message); }
    catch (...) {}
}
static QLabel *label(const QString &text, const char *name = "") {
    auto *widget=new QLabel(text); widget->setObjectName(QLatin1String(name));
    widget->setTextFormat(Qt::PlainText); return widget;
}
static QFrame *panel(const char *name) { auto *w=new QFrame; w->setObjectName(QLatin1String(name)); return w; }
class Switch final : public QAbstractButton {
public:
    explicit Switch(const QString &name) {
        setCheckable(true); setFixedSize(48,28); setCursor(Qt::PointingHandCursor);
        setAccessibleName(name);
    }
protected:
    void paintEvent(QPaintEvent *) override {
        QPainter p(this); p.setRenderHint(QPainter::Antialiasing);
        if (!isEnabled()) p.setOpacity(.5);
        p.setPen(Qt::NoPen);
        p.setBrush(isChecked() ? QColor("#8bc9b9") : QColor("#3d4c61"));
        p.drawRoundedRect(QRectF(1,1,46,26),13,13);
        p.setPen(Qt::NoPen); p.setBrush(isChecked() ? QColor("#142822") : QColor("#e3eaf3"));
        p.drawEllipse(QPointF(isChecked()?34:14,14),9,9);
    }
};
static QIcon brand(const char *name) {
    return QIcon(QStringLiteral(":/rustvpn/assets/")+QString::fromLatin1(name)+QStringLiteral(".png"));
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
                 const QColor &highlight, const QColor &outline) : accent(highlight), border(outline) {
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
        content->addWidget(name);
        if (!tags.isEmpty()) content->addWidget(label(tags.join(QStringLiteral(" · ")),"providerTags"));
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
    Window(const QString &path, bool smoke) : logPath(path) {
        setWindowTitle(QStringLiteral("RustVPN"));
        setFixedSize(560,482); setWindowFlag(Qt::WindowMaximizeButtonHint,false);
        setAutoFillBackground(true);
        setPalette(QApplication::palette());
        const auto foreground=palette().color(QPalette::Active,QPalette::WindowText);
        const auto background=palette().color(QPalette::Active,QPalette::Window);
#if QT_VERSION >= QT_VERSION_CHECK(6, 6, 0)
        accent=palette().color(QPalette::Active,QPalette::Accent);
#else
        accent=palette().color(QPalette::Active,QPalette::Highlight);
#endif
        setWindowIcon(icons::get(icons::Shield,accent));
        const auto blend=[&](int weight){
            const auto mix=[weight](int a,int b){return (a*weight+b*(100-weight))/100;};
            return QColor(mix(foreground.red(),background.red()),
                mix(foreground.green(),background.green()),mix(foreground.blue(),background.blue()));
        };
        accentInk=qGray(accent.rgb())>145?QColor("#151719"):QColor("#ffffff");
        cardBorder=blend(27);
        QFile stylesheet(QStringLiteral(":/rustvpn/style.qss"));
        if (stylesheet.open(QIODevice::ReadOnly)) {
            setStyleSheet(QString::fromUtf8(stylesheet.readAll())
                .replace(QStringLiteral("@muted@"),blend(65).name())
                .replace(QStringLiteral("@cardBorder@"),cardBorder.name())
                .replace(QStringLiteral("@settingsText@"),background.lightness()<128?QStringLiteral("#ffffff"):foreground.name())
                .replace(QStringLiteral("@accent@"),accent.name())
                .replace(QStringLiteral("@accentInk@"),accentInk.name()));
        }
        auto *root=new QVBoxLayout(this); root->setContentsMargins(18,14,18,12); root->setSpacing(8);
        auto *header=new QHBoxLayout; header->setSpacing(10);
        auto *pageTitle=label(QStringLiteral("RustVPN"),"title");
        header->addWidget(pageTitle);
        header->addStretch();
        tabs=new QTabBar;
        tabs->setObjectName(QStringLiteral("headerTabs"));
        tabs->setAccessibleName(QStringLiteral("RustVPN pages"));
        tabs->setExpanding(false);
        tabs->setCursor(Qt::PointingHandCursor);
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
        logs->setToolTip(QStringLiteral("Open the RustVPN diagnostic log."));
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
        connect(tabs,&QTabBar::currentChanged,this,[this,pageTitle](int index) {
            pages->setCurrentIndex(index);
            pageTitle->setText(index==1?QStringLiteral("VPN Settings"):
                index==2?QStringLiteral("DNS Settings"):QStringLiteral("RustVPN"));
        });
        root->addWidget(pages,1);
        for (auto *widget : findChildren<QWidget *>()) widget->setFocusPolicy(Qt::NoFocus);
        auto *trayMenu=new QMenu(this); trayMenu->addAction(QStringLiteral("Open RustVPN"),this,[this]{showNormal(); raise(); activateWindow(); poll();});
        trayAction=trayMenu->addAction(QStringLiteral("Connect"),this,[this]{toggleVpn();}); trayMenu->addSeparator();
        trayMenu->addAction(QStringLiteral("Open logs"),this,[this]{openLogs();});
        trayMenu->addAction(QStringLiteral("Quit"),qApp,&QApplication::quit);
        tray=new QSystemTrayIcon(windowIcon(),this); tray->setContextMenu(trayMenu);
        connect(tray,&QSystemTrayIcon::activated,this,[this](QSystemTrayIcon::ActivationReason why){
            if (why==QSystemTrayIcon::Trigger) { if(isVisible()) hide(); else {showNormal(); raise(); activateWindow(); poll();} }
        });
        if (!smoke && QSystemTrayIcon::isSystemTrayAvailable()) tray->show();
        selectedProvider=settings.value(QStringLiteral("provider"),QStringLiteral("riseup")).toString();
        if (!vpnCards.contains(selectedProvider)) selectedProvider=QStringLiteral("riseup");
        selectProvider(selectedProvider);
        autoConnectPending=!smoke && settings.value(QStringLiteral("autoConnect"),false).toBool();
        jobs.setMaxThreadCount(2);
        connect(&timer,&QTimer::timeout,this,[this]{poll();});
        if (!smoke) { timer.start(5000); QTimer::singleShot(0,this,[this]{run(QStringLiteral("startup"),{},{});}); }
        render();
    }
    ~Window() override {
        // A worker can still post its result to this window while the event loop is exiting.
        jobs.waitForDone();
    }
    bool smokeTest() {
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
                killSwitch->isEnabled() || stateLabel->text()!=QStringLiteral("Applying DNS…")) return false;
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
                !dnsMode->isEnabled() || !dnsFallback->isEnabled() || !killSwitch->isEnabled()) return false;
        for (auto *card : dnsChoices) {
            if (!card->choice->isEnabled()) return false;
        }
        dnsState.insert(QStringLiteral("global_route"),true);
        render();
        if (!dnsLabel->isHidden() || endpoint->text()!=QStringLiteral("Proton VPN • Quad9") ||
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
    void closeEvent(QCloseEvent *event) override { if(tray->isVisible()){hide();event->ignore();} else event->accept(); }
private:
    enum class Intent { None, Connect, Disconnect };
    enum class DnsSetup { Pending, Confirmed, Failed };
    QSettings settings;
    QString logPath, selectedProvider=QStringLiteral("riseup"), vpnState=QStringLiteral("unknown");
    QJsonObject latest, dnsState;
    bool operationBusy=false, polling=false, initialized=false;
    bool autoConnectPending=false, firewallArmed=false;
    DnsSetup dnsSetup=DnsSetup::Pending;
    quint64 generation=0;
    Intent intent=Intent::None;
    QTimer timer;
    QThreadPool jobs;
    QTabBar *tabs=nullptr;
    QStackedWidget *pages=nullptr;
    QColor accent, accentInk, cardBorder;
    QMap<QString,ProviderCard *> vpnCards;
    QPushButton *power=nullptr, *legacyStop=nullptr;
    QComboBox *region=nullptr, *protocol=nullptr;
    QComboBox *dnsMode=nullptr;
    QMap<QString,ProviderCard *> dnsChoices;
    QString dnsProvider;
    bool choosingProfile=false, enrollingWarp=false;
    QStackedWidget *vpnOptions=nullptr;
    QLabel *stateLabel=nullptr, *endpoint=nullptr, *profileNotice=nullptr, *dnsLabel=nullptr;
    QLabel *noticeText=nullptr;
    QFrame *notice=nullptr;
    Switch *dnsFallback=nullptr, *killSwitch=nullptr;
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
    QString loginEntry() const {
        return QDir(QStandardPaths::writableLocation(QStandardPaths::GenericConfigLocation))
            .filePath(QStringLiteral("autostart/rustvpn-login.desktop"));
    }
    bool setStartAtLogin(bool enabled) {
        const auto path=loginEntry();
        if (!enabled) return !QFileInfo::exists(path) || QFile::remove(path);
        const auto executable=QCoreApplication::applicationFilePath();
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
        const auto content=QStringLiteral("[Desktop Entry]\nType=Application\nName=RustVPN\nExec=\"%1\" --tray\n").arg(quoted).toUtf8();
        QSaveFile file(path);
        return file.open(QIODevice::WriteOnly) && file.write(content)==content.size() && file.commit();
    }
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
        profileNotice=label(QStringLiteral("WireGuard Profile Missing"),"profileNotice");
        profileNotice->hide();
        cardBox->addWidget(profileNotice,0,Qt::AlignHCenter);
        cardBox->addStretch(); box->addLayout(cardBox,1);
        auto *options=new QWidget(page);
        auto *rows=settingsLayout(options);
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
        killSwitch=addToggle(QStringLiteral("Kill switch"),
            QStringLiteral("Block traffic outside the VPN during activation and after a tunnel drop. Disconnect or turn this off to restore access."),
            settings.value(QStringLiteral("killSwitch"),false).toBool());
        connect(killSwitch,&QAbstractButton::clicked,this,[this](bool enabled){
            killSwitch->setChecked(!enabled);
            run(enabled?QStringLiteral("kill_setup"):QStringLiteral("kill_release"),{},{});
        });
        auto *autoConnect=addToggle(QStringLiteral("Auto-connect"),
            QStringLiteral("Connect to the selected VPN when RustVPN starts."),settings.value(QStringLiteral("autoConnect"),false).toBool());
        connect(autoConnect,&QAbstractButton::clicked,this,[this](bool enabled) {
            settings.setValue(QStringLiteral("autoConnect"),enabled);
            if (!enabled) autoConnectPending=false;
        });
        auto *autoStart=addToggle(QStringLiteral("Start at login"),
            QStringLiteral("Start RustVPN in the system tray when you log in."),QFileInfo::exists(loginEntry()));
        connect(autoStart,&QAbstractButton::clicked,this,[this,autoStart](bool enabled) {
            if (setStartAtLogin(enabled)) return;
            autoStart->setChecked(!enabled);
            error(QStringLiteral("Could not update the RustVPN autostart entry."));
        });
        box->addWidget(options);
        auto *info=new QHBoxLayout; info->addStretch();
        legacyStop=new QPushButton(QStringLiteral("Stop previous VPN")); legacyStop->hide(); info->addWidget(legacyStop);
        connect(legacyStop,&QPushButton::clicked,this,[this]{run(QStringLiteral("legacy_stop"),{},{});}); box->addLayout(info);
        return page;
    }
    QWidget *providerPage() {
        auto *page=new QWidget;
        auto *box=providerLayout(page);
        auto *group=new QButtonGroup(page);
        const auto add=[&](const QString &id, const QString &title, const QIcon &icon, const QStringList &tags) {
            auto *card=new ProviderCard(title,icon,tags,privacyPolicy(id),accent,cardBorder);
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
            auto *combo=new QComboBox;
            combo->setAccessibleName(name);
            combo->setFixedSize(180,32);
            row->addWidget(combo);
            rows->addLayout(row);
            return combo;
        };
        region=addOption(QStringLiteral("VPN region"));
        region->setToolTip(QStringLiteral("Choose a Riseup gateway region, or let RustVPN rank the available gateways."));
        protocol=addOption(QStringLiteral("VPN protocol"));
        protocol->setToolTip(QStringLiteral("UDP is the default. Try TCP if your network blocks OpenVPN over UDP."));
        vpnOptions->addWidget(riseupOptions);
        const char *regions[][2]={{"Automatic","auto"},{"Montreal","mtl"},{"Miami","mia"},{"Paris","par"},{"Amsterdam","ams"}};
        for (const auto &choice : regions)
            region->addItem(QString::fromLatin1(choice[0]),QString::fromLatin1(choice[1]));
        protocol->addItem(QStringLiteral("OpenVPN UDP"),QStringLiteral("udp"));
        protocol->addItem(QStringLiteral("OpenVPN TCP"),QStringLiteral("tcp"));
        region->setCurrentIndex(qMax(0,region->findData(settings.value(QStringLiteral("region")))));
        protocol->setCurrentIndex(qMax(0,protocol->findData(settings.value(QStringLiteral("riseupProtocol")))));
        connect(region,&QComboBox::currentIndexChanged,this,[this]{
            settings.setValue(QStringLiteral("region"),region->currentData()); render();
        });
        connect(protocol,&QComboBox::currentIndexChanged,this,[this]{
            settings.setValue(QStringLiteral("riseupProtocol"),protocol->currentData()); render();
        });
        vpnOptions->addWidget(new QWidget);
        auto *protonOptions=new QWidget;
        auto *protonRows=settingsLayout(protonOptions);
        protonInstructions=label(QStringLiteral("Generate a Linux WireGuard profile in your Proton account."));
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
    QWidget *dnsPage() {
        auto *page=new QWidget;
        auto *box=providerLayout(page);
        dnsProvider=settings.value(QStringLiteral("dnsProfile"),QStringLiteral("default")).toString();
        if (!QStringList{QStringLiteral("default"),QStringLiteral("quad9"),QStringLiteral("adguard")}.contains(dnsProvider))
            dnsProvider=QStringLiteral("default");
        auto *dnsCards=new QButtonGroup(page);
        const auto add=[&](const QString &id,const QString &name,const QIcon &icon,const QStringList &tags) {
            auto *card=new ProviderCard(name,icon,tags,privacyPolicy(id),accent,cardBorder);
            dnsCards->addButton(card->choice);
            dnsChoices.insert(id,card);
            card->choice->setChecked(dnsProvider==id);
            box->addWidget(card);
            connect(card->choice,&QPushButton::clicked,this,[this,id]{selectDns(id);});
        };
        add(QStringLiteral("default"),QStringLiteral("VPN Default"),icons::get(icons::Shield),{});
        add(QStringLiteral("quad9"),QStringLiteral("Quad9"),brand("quad9"),{QStringLiteral("Malware Filtering"),QStringLiteral("No Logs")});
        add(QStringLiteral("adguard"),QStringLiteral("AdGuard DNS"),brand("adguard"),{QStringLiteral("Ad Blocking"),QStringLiteral("Minimal Logs")});
        dnsChoices.value(QStringLiteral("default"))->choice->setToolTip(QStringLiteral("Use DNS from the VPN profile."));
        dnsChoices.value(QStringLiteral("quad9"))->choice->setToolTip(QStringLiteral("Use Quad9’s encrypted resolver on the RustVPN connection."));
        dnsChoices.value(QStringLiteral("adguard"))->choice->setToolTip(QStringLiteral("Use AdGuard’s encrypted resolver on the RustVPN connection."));

        dnsOptions=new QWidget;
        auto *rows=settingsLayout(dnsOptions);
        auto *row=new QHBoxLayout;
        row->addWidget(label(QStringLiteral("DNS protocol"),"settingsLabel"));
        row->addStretch();
        dnsMode=new QComboBox;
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
        dnsFallback->setChecked(settings.value(QStringLiteral("dnsFallback"),
            settings.value(QStringLiteral("dnsMode")).toString()==QStringLiteral("auto")).toBool());
        fallback->addWidget(dnsFallback);
        rows->addLayout(fallback);
        auto *state=new QHBoxLayout;
        dnsLabel=label(QStringLiteral("Checking…"),"muted");
        state->addWidget(dnsLabel);
        state->addStretch();
        rows->addLayout(state);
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
    bool preferredDnsAvailable() const {
        return dnsState.value(dnsMode->currentData().toString()==QStringLiteral("doq")?
            QStringLiteral("doq_available"):QStringLiteral("available")).toBool();
    }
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
    bool usingWireGuard() const { return selectedProvider!=QStringLiteral("riseup"); }
    QString providerTitle() const { return vpnCards.value(selectedProvider)->choice->accessibleName(); }
    void selectProvider(const QString &id) {
        auto *card=vpnCards.value(id);
        if (!card) return;
        selectedProvider=id;
        settings.setValue(QStringLiteral("provider"),id);
        card->choice->setChecked(true);
        vpnOptions->setCurrentIndex(id==QStringLiteral("proton")?2:usingWireGuard()?1:0);
        if (initialized) {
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
        const bool ready=initialized && vpnState!=QStringLiteral("unknown") && vpnState!=QStringLiteral("unavailable") && vpnState!=QStringLiteral("legacy");
        QString text=enrollingWarp?QStringLiteral("Registering WARP…"):
            display==QStringLiteral("connected")?(dnsSetup==DnsSetup::Failed?QStringLiteral("VPN active"):
                dnsSetup==DnsSetup::Confirmed?QStringLiteral("Connected"):QStringLiteral("Applying DNS…")):
            display==QStringLiteral("connecting")?QStringLiteral("Connecting…"):
            display==QStringLiteral("disconnecting")?QStringLiteral("Disconnecting…"):
            (display==QStringLiteral("disconnected") || display==QStringLiteral("needs_setup"))?
                (firewallArmed?QStringLiteral("Traffic blocked"):QStringLiteral("Disconnected")):
            display==QStringLiteral("legacy")?QStringLiteral("Previous VPN active"):
            display==QStringLiteral("unavailable")?QStringLiteral("Service unavailable"):initialized?QStringLiteral("Status unavailable"):QStringLiteral("Checking…");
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
        power->setEnabled(!operationBusy && ready && display!=QStringLiteral("disconnecting"));
        killSwitch->setEnabled(initialized && !operationBusy && !engaged);
        power->setAccessibleName(engaged?QStringLiteral("Disconnect VPN"):QStringLiteral("Connect VPN"));
        power->setToolTip(protonMissing?QStringLiteral("Import a WireGuard profile in the VPN tab"):power->accessibleName());
        wireguardSetupAction->setVisible(selectedProvider==QStringLiteral("warp") && ready && !engaged);
        protonImport->setEnabled(!operationBusy && !engaged && !choosingProfile);
        const auto protonState=latest.value(QStringLiteral("proton")).toObject().value(QStringLiteral("state")).toString();
        const bool protonReady=protonState==QStringLiteral("disconnected") || active(protonState);
        protonInstructions->setText(protonReady?QStringLiteral("Generate a new profile to change Proton servers."):
            QStringLiteral("Generate a Linux WireGuard profile in your Proton account."));
        protonImport->setText(protonReady?QStringLiteral("Replace profile…"):QStringLiteral("Import profile…"));
        wireguardSetupAction->setEnabled(!operationBusy && !choosingProfile);
        region->setEnabled(!operationBusy && !engaged); protocol->setEnabled(!operationBusy && !engaged);
        for (auto *card : vpnCards) {
            card->choice->setEnabled(!operationBusy && !engaged);
            card->setDimmed(engaged);
        }
        legacyStop->setVisible(vpnState==QStringLiteral("legacy")); legacyStop->setEnabled(!operationBusy);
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
        if (online && dnsSetup==DnsSetup::Pending) dnsLabel->setText(QStringLiteral("Applying encrypted DNS…"));
        else if(dnsState.isEmpty()) dnsLabel->setText(QStringLiteral("Checking DNS…"));
        else dnsLabel->setText(dnsSetup==DnsSetup::Confirmed && dnsOn?QStringLiteral("Encrypted DNS active"):
                systemRoute?QString():
                !online?QStringLiteral("Applies when RustVPN is connected"):
                dnsSetup==DnsSetup::Failed?QStringLiteral("Encrypted DNS could not be confirmed"):QString());
        dnsLabel->setVisible(!dnsLabel->text().isEmpty());
        const auto mode=dnsState.value(QStringLiteral("mode")).toString();
        const auto activeDns=dnsOn?(mode.startsWith(QStringLiteral("adguard-"))?QStringLiteral("AdGuard DNS"):
            mode.startsWith(QStringLiteral("quad9-"))?QStringLiteral("Quad9"):QStringLiteral("Encrypted DNS")):
            defaultDns() && online && !systemRoute?QStringLiteral("VPN Default"):QStringLiteral("System DNS");
        const auto preferredDns=dnsChoices.value(dnsProvider)->choice->accessibleName();
        endpoint->setText(QStringLiteral("%1 • %2").arg(providerTitle(),preferredDns));
        endpoint->setToolTip(defaultDns()?QStringLiteral("DNS is configured by the NetworkManager VPN profile."):
            dnsState.isEmpty()?QStringLiteral("Checking the active resolver"):
            QStringLiteral("Active resolver: %1").arg(activeDns));
        dnsLabel->setToolTip(QStringLiteral("The RustVPN background service applies encrypted DNS while the VPN is active."));
        tray->setToolTip(QStringLiteral("RustVPN · ")+text); trayAction->setText(engaged?QStringLiteral("Disconnect"):QStringLiteral("Connect")); trayAction->setEnabled(power->isEnabled());
        const int interval=intent!=Intent::None || (online && dnsSetup==DnsSetup::Pending) || activeTransition()?250:isVisible()?5000:30000;
        if(timer.interval()!=interval) timer.setInterval(interval);
    }
    bool activeTransition() const { return vpnState==QStringLiteral("connecting") || vpnState==QStringLiteral("disconnecting"); }
    void error(const QString &text) {
        qWarning().noquote()<<text; noticeText->setText(text.section('\n',0,0).left(150)); noticeText->setToolTip(text); notice->show();
    }
    QString connectionOptions() const {
        const auto transport=usingWireGuard()?QStringLiteral("endpoint/wireguard"):
            region->currentData().toString()+QStringLiteral("/")+protocol->currentData().toString();
        return transport+QStringLiteral("/")+(defaultDns()?QStringLiteral("default"):dnsSelection())+
            (killSwitch->isChecked()?QStringLiteral("/guard"):QString());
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
        if (id==QStringLiteral("default")) { if(id!=dnsProvider) commitDns(id); return; }
        dnsChoices.value(dnsProvider)->choice->setChecked(true);
        operationBusy=true;
        render();
        background([]{return invoke(QStringLiteral("dns_setup_status"));},[this,id](const QJsonObject &reply) {
            operationBusy=false;
            if (!canEditDns()) { render(); return; }
            if (!reply.value(QStringLiteral("ok")).toBool()) {
                error(reply.value(QStringLiteral("message")).toString());
            } else if (reply.value(QStringLiteral("service_ready")).toBool()) {
                if (id!=dnsProvider) commitDns(id);
            } else {
                QMessageBox prompt(QMessageBox::Information,QStringLiteral("Set up encrypted VPN DNS"),
                    QStringLiteral("RustVPN needs a background service to set DNS."),
                    QMessageBox::NoButton,this);
                auto *approve=prompt.addButton(QStringLiteral("Set up DNS"),QMessageBox::AcceptRole);
                auto *later=prompt.addButton(QStringLiteral("Cancel"),QMessageBox::RejectRole);
                prompt.setDefaultButton(later);
                operationBusy=true;
                prompt.exec();
                operationBusy=false;
                if (prompt.clickedButton()==approve) run(QStringLiteral("dns_setup"),id,{});
            }
            render();
        });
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
    void poll() {
        if(polling || (operationBusy && intent!=Intent::None)) return;
        polling=true; const auto epoch=generation;
        background([]{return invoke(QStringLiteral("snapshot"));},[this,epoch](const QJsonObject &reply){
            polling=false;
            if(epoch!=generation) { QTimer::singleShot(0,this,[this]{poll();}); return; }
            if(!reply.value(QStringLiteral("ok")).toBool()) {error(reply.value(QStringLiteral("message")).toString());return;}
            latest=reply; dnsState=reply.value(QStringLiteral("dns")).toObject();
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
            } else if (defaultDns() || dnsMatchesSelection()) dnsSetup=DnsSetup::Confirmed;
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
        operationBusy=true; ++generation; notice->hide();
        qInfo().noquote()<<"Request:"<<action<<a
            <<(action==QStringLiteral("wireguard_import")?QString():b);
        render();
        QElapsedTimer elapsed;
        elapsed.start();
        background([action,a,b]{return invoke(action,a,b);},[this,action,a,elapsed](const QJsonObject &reply){
            operationBusy=false; ++generation;
            if(action==QStringLiteral("warp_enroll")) enrollingWarp=false;
            const auto message=reply.value(QStringLiteral("message")).toString();
            if(!reply.value(QStringLiteral("ok")).toBool()) {
                qWarning().noquote()<<action<<"failed after"<<elapsed.elapsed()<<"ms";
                intent=Intent::None;
                error(action+QStringLiteral(": ")+message);
            }
            else {
                if(action==QStringLiteral("warp_enroll") || (action==QStringLiteral("wireguard_import") && a==QStringLiteral("warp"))) {
                    toggleVpn(true);
                    return;
                }
                qInfo().noquote()<<action<<"succeeded in"<<elapsed.elapsed()<<"ms:"<<message;
                if(action==QStringLiteral("dns_setup")) { commitDns(a); poll(); return; }
                if(action==QStringLiteral("riseup_setup")) { requestVpn(false); return; }
                if(action==QStringLiteral("kill_setup") || action==QStringLiteral("kill_release")) {
                    const bool enabled=action==QStringLiteral("kill_setup");
                    settings.setValue(QStringLiteral("killSwitch"),enabled);
                    killSwitch->setChecked(enabled);
                    if(!enabled) firewallArmed=false;
                }
                if(action==QStringLiteral("connect")) {
                    const auto dnsError=reply.value(QStringLiteral("dns_error")).toString();
                    dnsSetup=dnsError.isEmpty()?DnsSetup::Confirmed:DnsSetup::Failed;
                    firewallArmed=killSwitch->isChecked();
                    intent=Intent::None;
                    vpnState=QStringLiteral("connected");
                    if(!dnsError.isEmpty()) error(dnsError);
                }
                if(action==QStringLiteral("disconnect")) {
                    intent=Intent::None;
                    vpnState=QStringLiteral("disconnected");
                    latest.insert(selectedProvider,QJsonObject{{"state",vpnState}});
                    firewallArmed=false;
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
    void enrollWarp() {
        if(choosingProfile) return;
        choosingProfile=true;
        QMessageBox consent(QMessageBox::Question,QStringLiteral("Enable Cloudflare WARP"),
            QStringLiteral("RustVPN uses Cloudflare’s undocumented registration API to create a WireGuard profile. "
                           "Cloudflare may change the API without notice. Continue under the "
                           "<a href='https://www.cloudflare.com/application/terms/'>Cloudflare WARP Terms of Service</a>?"),
            QMessageBox::Yes | QMessageBox::Cancel,this);
        consent.setTextFormat(Qt::RichText);
        consent.setTextInteractionFlags(Qt::TextBrowserInteraction);
        consent.setDefaultButton(QMessageBox::Cancel);
        const bool accepted=consent.exec()==QMessageBox::Yes;
        choosingProfile=false;
        if(accepted) {
            enrollingWarp=true;
            run(QStringLiteral("warp_enroll"),{},{});
        }
    }
    void requestVpn(bool down) {
        if (!down && customDns() && !preferredDnsAvailable() && !dnsFallback->isChecked()) {
            error(QStringLiteral("The selected DNS protocol is unavailable. Choose another protocol or enable fallbacks."));
            return;
        }
        intent=down?Intent::Disconnect:Intent::Connect;
        dnsSetup=DnsSetup::Pending;
        run(down?QStringLiteral("disconnect"):QStringLiteral("connect"),selectedProvider,down?QString():connectionOptions());
    }
    void toggleVpn(bool profileSaved=false) {
        if(operationBusy || choosingProfile || (!profileSaved && !power->isEnabled())) return;
        autoConnectPending=false;
        const bool down=active(vpnState) || intent==Intent::Connect;
        if (!down && usingWireGuard() && vpnState==QStringLiteral("needs_setup") && !profileSaved) {
            if(selectedProvider==QStringLiteral("warp")) enrollWarp();
            else tabs->setCurrentIndex(1);
            return;
        }
        if (down || usingWireGuard()) { requestVpn(down); return; }
        operationBusy=true;
        render();
        background([]{return invoke(QStringLiteral("dns_setup_status"));},[this](const QJsonObject &reply) {
            if (reply.value(QStringLiteral("service_ready")).toBool()) {
                operationBusy=false;
                requestVpn(false);
                return;
            }
            if (!reply.value(QStringLiteral("ok")).toBool()) {
                operationBusy=false;
                error(reply.value(QStringLiteral("message")).toString());
                render();
                return;
            }
            const auto consent=QMessageBox::question(this,QStringLiteral("Set up Riseup"),
                QStringLiteral("RustVPN needs its background service to block IPv6 while Riseup is connected."),
                QMessageBox::Yes|QMessageBox::Cancel,QMessageBox::Cancel);
            operationBusy=false;
            if (consent==QMessageBox::Yes) run(QStringLiteral("riseup_setup"),{},{});
            else render();
        });
    }
};
static void importPreferences() {
    QSettings previous(QString::fromLatin1(legacy::Organization),QString::fromLatin1(legacy::Application));
    QSettings current;
    const QFileInfo old(previous.fileName());
    if(old.isFile() && !old.isSymLink() && old.ownerId()==geteuid() && !QFileInfo::exists(current.fileName())) {
        QDir().mkpath(QFileInfo(current.fileName()).absolutePath());
        if(QFile::rename(previous.fileName(),current.fileName())) current.sync();
    }
}
int main(int argc,char **argv) {
    if(argc>1 && !std::strcmp(argv[1],"--dns-router")) return rustvpn_headless();
    if(geteuid()==0) {std::fputs("Run RustVPN as your regular user.\n",stderr);return 1;}
    QApplication app(argc,argv); QApplication::setFont(QFontDatabase::systemFont(QFontDatabase::GeneralFont));
    QCoreApplication::setOrganizationName(QStringLiteral("RustVPN"));
    QCoreApplication::setApplicationName(QStringLiteral("RustVPN")); QCoreApplication::setApplicationVersion(QStringLiteral("0.8.7"));
    const bool smoke=app.arguments().contains(QStringLiteral("--smoke-test"));
    std::unique_ptr<QTemporaryDir> testSettings;
    if(smoke) {
        QStandardPaths::setTestModeEnabled(true);
        testSettings=std::make_unique<QTemporaryDir>();
        if(!testSettings->isValid()) return 1;
        QSettings::setPath(QSettings::NativeFormat,QSettings::UserScope,testSettings->path());
    }
    // Hold the previous instance lock as well to prevent concurrent old/new GUIs.
    const auto oldData=QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation)+QLatin1Char('/')+QString::fromLatin1(legacy::QtDataDirectory);
    std::unique_ptr<QLockFile> previousLock;
    if(!smoke && QDir(oldData).exists()) {
        previousLock=std::make_unique<QLockFile>(oldData+QStringLiteral("/instance.lock"));
        if(!previousLock->tryLock(0)) {std::fputs("Quit the previous app from its tray menu before starting RustVPN.\n",stderr);return 0;}
    }
    if(!smoke) importPreferences();
    const auto location=QStandardPaths::writableLocation(QStandardPaths::AppLocalDataLocation); if(!smoke) QDir().mkpath(location);
    QLockFile lock(location+QStringLiteral("/instance.lock"));
    if(!smoke && !lock.tryLock(0)) {std::fputs("RustVPN is already running in the tray.\n",stderr);return 0;}
    const auto path=smoke?std::string():diagnostics::initialize(); qInstallMessageHandler(qtLog);
    qInfo().noquote()<<"RustVPN"<<QCoreApplication::applicationVersion()<<"started; PID"<<getpid()<<"log:"<<QString::fromStdString(path);
    Window window(QString::fromStdString(path),smoke);
    if(!app.arguments().contains(QStringLiteral("--tray")) || !QSystemTrayIcon::isSystemTrayAvailable()) window.show();
    if(smoke) QTimer::singleShot(0,&app,[&window]{QCoreApplication::exit(window.smokeTest()?0:1);});
    const int result=app.exec(); qInfo()<<"Application exiting:"<<result; return result;
}
