pub struct Labels {
    pub scheduled: &'static str,
    pub reset: &'static str,
    pub cancel: &'static str,
    pub quit: &'static str,
    pub warning: &'static str,
    pub failed: &'static str,
    pub complete: &'static str,
    pub scope: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MaintenanceLocale {
    Zh,
    En,
    Ru,
}

impl MaintenanceLocale {
    fn from_locale(locale: &str) -> Self {
        let locale = locale.to_lowercase();
        if locale.starts_with("zh") {
            Self::Zh
        } else if locale.starts_with("ru") {
            Self::Ru
        } else {
            Self::En
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Zh => "zh",
            Self::En => "en",
            Self::Ru => "ru",
        }
    }
}

pub fn language(locale: &str) -> &'static str {
    MaintenanceLocale::from_locale(locale).as_str()
}

pub fn labels(locale: &str) -> Labels {
    match MaintenanceLocale::from_locale(locale) {
        MaintenanceLocale::Zh => Labels {
            scheduled: "已安排数据重置；助手将在当前程序退出后清理固定数据目录。",
            reset: "重置数据并重新启动",
            cancel: "取消",
            quit: "退出",
            warning: "将彻底重置此客户端之前的所有本机数据。确定继续？",
            failed: "本地数据重置失败，可能已删除部分内容。请保留下面的原因，关闭占用程序后重试。",
            complete: "本地数据已重置；请重新登录并配置。",
            scope: "仅重置下列当前产品与当前环境的固定数据目录：",
        },
        MaintenanceLocale::Ru => Labels {
            scheduled: "Сброс запланирован. Помощник очистит каталог данных после выхода из программы.",
            reset: "Сбросить данные и перезапустить",
            cancel: "Отмена",
            quit: "Выйти",
            warning: "Все прежние локальные данные этого клиента будут полностью сброшены. Продолжить?",
            failed: "Сброс локальных данных не выполнен; часть данных могла быть удалена. Сохраните причину ниже, закройте программы, удерживающие файлы, и повторите попытку.",
            complete: "Локальные данные сброшены. Войдите и настройте программу заново.",
            scope: "Сбрасывается только фиксированный каталог данных этого продукта и среды:",
        },
        MaintenanceLocale::En => Labels {
            scheduled: "Data reset scheduled. The helper will clear the fixed data directory after this program exits.",
            reset: "Reset data and restart",
            cancel: "Cancel",
            quit: "Quit",
            warning: "This will completely reset all previous local data for this client. Continue?",
            failed: "Local data reset failed; some data may already be deleted. Keep the cause below, close programs holding files and retry.",
            complete: "Local data reset. Sign in and configure again.",
            scope: "Reset only this product and environment's fixed data directory:",
        },
    }
}
