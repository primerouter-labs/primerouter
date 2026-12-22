// Generated from owning declarations and private canonical translations.
use primerouter_error_contract::FailureRecord;

#[rustfmt::skip]
fn definition(biz_code: i32) -> Option<(&'static str, [&'static str; 3], &'static [&'static str])> {
    match biz_code {
        100001 => Some(("INVALID_PARAMETER", ["The submitted data is invalid.", "提交的数据无效。", "Отправленные данные некорректны."], &[])),
        100002 => Some(("UNAUTHORIZED", ["Your session has expired. Sign in again.", "登录已过期，请重新登录。", "Сессия истекла. Войдите снова."], &[])),
        100003 => Some(("FORBIDDEN", ["You do not have permission to perform this action.", "你没有执行此操作的权限。", "Недостаточно прав для этого действия."], &[])),
        100004 => Some(("NOT_FOUND", ["The requested resource was not found.", "请求的资源不存在。", "Запрошенный ресурс не найден."], &[])),
        100005 => Some(("METHOD_NOT_ALLOWED", ["This request method is not supported.", "不支持当前请求方法。", "Метод запроса не поддерживается."], &[])),
        100006 => Some(("INTERNAL_ERROR", ["The server failed to complete the request.", "服务器处理请求失败。", "Сервер не смог выполнить запрос."], &[])),
        100007 => Some(("SERVICE_UNAVAILABLE", ["The service is temporarily unavailable.", "服务暂时不可用。", "Сервис временно недоступен."], &[])),
        100008 => Some(("INVALID_CREDENTIALS", ["The email or password is incorrect.", "邮箱或密码错误。", "Неверный email или пароль."], &[])),
        100009 => Some(("PARAMETER_MISSING", ["A required field is missing.", "缺少必填字段。", "Не заполнено обязательное поле."], &[])),
        100010 => Some(("PARAMETER_FORMAT_ERROR", ["Parameter format error.", "请求参数格式无效。", "Формат параметров запроса недействителен."], &[])),
        100011 => Some(("PARAMETER_BINDING_ERROR", ["Parameter binding error.", "请求参数绑定失败。", "Не удалось привязать параметры запроса."], &[])),
        100012 => Some(("PARAMETER_CONSTRAINT_VIOLATION", ["Parameter constraint violation.", "请求参数不符合约束。", "Параметры запроса не проходят проверку ограничений."], &[])),
        100013 => Some(("OPERATION_INTERRUPTED", ["The operation attempt was interrupted", "操作尝试被中断", "Попытка выполнения операции была прервана"], &[])),
        380001 => Some(("DESKTOP_STARTUP_ACTION_FORBIDDEN", ["Startup actions are only available in the startup window", "启动操作仅可在启动窗口中执行", "Действия запуска доступны только в окне запуска"], &[])),
        380002 => Some(("DESKTOP_WINDOW_OPERATION_FAILED", ["Desktop window operation failed", "桌面窗口操作失败", "Не удалось выполнить действие с окном приложения"], &[])),
        380003 => Some(("DESKTOP_STARTUP_FAILED", ["The desktop client could not start", "桌面客户端无法启动", "Не удалось запустить настольный клиент"], &[])),
        380004 => Some(("DESKTOP_RESTART_FAILED", ["The desktop client could not restart", "桌面客户端无法重新启动", "Не удалось перезапустить настольный клиент"], &[])),
        380005 => Some(("DESKTOP_FILE_SAVE_FAILED", ["The export file could not be saved", "无法保存导出文件", "Не удалось сохранить файл экспорта"], &[])),
        _ => None,
    }
}

#[rustfmt::skip]
pub(crate) fn failure_message(locale: &str, failure: &FailureRecord) -> String {
    let language = locale.split(['-', '_']).next().unwrap_or("en").to_ascii_lowercase();
    let index = match language.as_str() { "zh" => 1, "ru" => 2, _ => 0 };
    let (_, messages, parameters) = definition(failure.identity.biz_code())
        .filter(|(code, _, _)| *code == failure.identity.error_code())
        .unwrap_or(("INTERNAL_ERROR", ["The server failed to complete the request.", "服务器处理请求失败。", "Сервер не смог выполнить запрос."], &[]));
    let mut message = messages[index].to_string();
    for key in parameters {
        let value = match failure.params.get(*key) {
            Some(value) if value.is_string() => value.as_str().unwrap_or("—").to_string(),
            Some(value) if value.is_number() || value.is_boolean() => value.to_string(),
            _ => "—".to_string(),
        };
        message = message.replace(&format!("{{{{{key}}}}}"), &value).replace(&format!("{{{key}}}"), &value);
    }
    message
}
