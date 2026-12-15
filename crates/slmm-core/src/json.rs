//! Помощники чтения `serde_json::Value`.
//!
//! Самого разбора и записи JSON здесь нет — это делает `serde_json`. Функции
//! повторяют поведение `core/json.h`: поле с чужим типом не ошибка, а повод
//! взять значение по умолчанию. Поэтому испорченный `config.json` не роняет
//! запуск, а читается настолько, насколько это возможно.

use serde_json::{Map, Value};

/// Объект по ключу. Не объект — `None`, как будто ключа нет.
pub(crate) fn section<'a>(object: &'a Value, key: &str) -> Option<&'a Value> {
    object.get(key).filter(|value| value.is_object())
}

/// Строка по ключу; отсутствие и чужой тип дают пустую строку.
pub(crate) fn get_string(object: &Value, key: &str) -> String {
    object
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Строка по ключу с запасным значением.
pub(crate) fn get_string_or(object: &Value, key: &str, fallback: &str) -> String {
    match object.get(key).and_then(Value::as_str) {
        Some(value) => value.to_owned(),
        None => fallback.to_owned(),
    }
}

/// Булево по ключу; отсутствие и чужой тип дают `fallback`.
pub(crate) fn get_bool(object: &Value, key: &str, fallback: bool) -> bool {
    object.get(key).and_then(Value::as_bool).unwrap_or(fallback)
}

/// Целое по ключу. Число округляется и прижимается к ±1e9, как в C++:
/// файл может содержать 1e300, а такое значение обязано остаться числом.
pub(crate) fn get_int(object: &Value, key: &str, fallback: i64) -> i64 {
    object
        .get(key)
        .map_or(fallback, |value| value_int(value, fallback))
}

/// Целое по ключу, прижатое к диапазону.
pub(crate) fn get_int_clamped(object: &Value, key: &str, fallback: i64, min: i64, max: i64) -> i64 {
    get_int(object, key, fallback).clamp(min, max)
}

/// Целое из значения: общий случай для чисел внутри объектов, ключ которых
/// заранее неизвестен (сдвиги текста, цвета).
pub(crate) fn value_int(value: &Value, fallback: i64) -> i64 {
    match value.as_f64() {
        Some(number) if number.is_finite() => number.round().clamp(-1.0e9, 1.0e9) as i64,
        _ => fallback,
    }
}

/// JSON-строка.
pub(crate) fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

/// JSON-число.
pub(crate) fn number(value: i64) -> Value {
    Value::from(value)
}

/// JSON-объект из пар ключ-значение. Порядок ключей в файле задаёт `serde_json`
/// (BTreeMap), поэтому вывод стабилен и не зависит от порядка вставки.
pub(crate) fn object<const N: usize>(entries: [(&str, Value); N]) -> Value {
    let map: Map<String, Value> = entries
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect();
    Value::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tolerates_wrong_types() {
        let value = json!({
            "name": "ok",
            "count": 4.6,
            "flag": true,
            "object": { "inner": 1 },
        });
        assert_eq!(get_string(&value, "name"), "ok");
        assert_eq!(get_string(&value, "missing"), "");
        assert_eq!(get_string(&value, "count"), ""); // число вместо строки
        assert_eq!(get_int(&value, "count", 0), 5); // округление, а не отсечение
        assert_eq!(get_int(&value, "name", 7), 7);
        assert!(get_bool(&value, "flag", false));
        assert!(!get_bool(&value, "name", false));
        assert!(section(&value, "object").is_some());
        assert!(section(&value, "name").is_none());
        assert_eq!(get_int(&value, "missing", 3), 3);
    }

    #[test]
    fn huge_numbers_stay_inside_range() {
        let value = json!({ "big": 1e300, "small": -1e300 });
        assert_eq!(get_int(&value, "big", 0), 1_000_000_000);
        assert_eq!(get_int(&value, "small", 0), -1_000_000_000);
    }

    #[test]
    fn writes_objects_with_requested_values() {
        let written = object([
            ("name", text("slate")),
            ("size", number(12)),
            ("nested", object([("flag", Value::Bool(true))])),
        ]);
        assert_eq!(
            written,
            json!({ "name": "slate", "size": 12, "nested": { "flag": true } })
        );
    }
}
