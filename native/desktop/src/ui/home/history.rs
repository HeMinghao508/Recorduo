//! History is a projection of the shelf. Keep the original indices for
//! selection, cover requests and commands, including after a search.
use crate::ui::Locale;
use serde::Deserialize;
use serde_json::Value;
use std::cmp::Reverse;

pub(in crate::ui) const FILTERS: [&str; 5] = [
    "全部项目|All projects", "最近 7 天|Last 7 days", "最近 30 天|Last 30 days",
    "已置顶|Pinned", "失效项目|Missing files",
];
pub(in crate::ui) const SORTS: [&str; 3] = [
    "最近打开|Last opened", "最后修改|Last modified", "项目名称|Project name",
];

// Count local calendar days, not 24-hour periods. Starting the year in
// March keeps February 29 at its end and avoids DST boundary arithmetic.
fn day(year: u16, month: u16, date: u16) -> i32 {
    let y = i32::from(year) - i32::from(month <= 2);
    let m = (i32::from(month) + 9) % 12;
    365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + i32::from(date)
}

fn today() -> i32 {
    let mut now = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut now) };
    day(now.wYear, now.wMonth, now.wDay)
}

fn local(entry: &Value) -> Option<[u16; 5]> {
    <[u16; 5]>::deserialize(entry.get("modifiedLocal")?).ok()
}

fn included(entry: &Value, filter: u8, now: i32) -> bool {
    match filter {
        1 | 2 => local(entry).is_some_and(|[y, m, d, _, _]| {
            let days = if filter == 1 { 7 } else { 30 };
            (0..days).contains(&(now - day(y, m, d)))
        }),
        3 => entry["pinned"] == true,
        4 => entry["missing"] == true,
        _ => true,
    }
}

pub(in crate::ui) fn order(
    entries: &[Value],
    indices: impl IntoIterator<Item = usize>,
    filter: u8,
    sort: u8,
    reverse: bool,
    pins_first: bool,
) -> Vec<usize> {
    let now = if matches!(filter, 1 | 2) { today() } else { 0 };
    let mut rows: Vec<_> = indices.into_iter()
        .filter(|&i| entries.get(i).is_some_and(|e| included(e, filter, now)))
        .collect();
    let group = |i: usize| pins_first && entries[i]["pinned"] != true;
    if sort == 2 {
        let name = |i: usize| {
            let e = &entries[i];
            e["title"].as_str().filter(|s| !s.is_empty())
                .or_else(|| e["name"].as_str()).unwrap_or_default().to_lowercase()
        };
        if reverse {
            rows.sort_by_cached_key(|&i| (group(i), Reverse(name(i))));
        } else {
            rows.sort_by_cached_key(|&i| (group(i), name(i)));
        }
    } else {
        // Rank 0 is newest, whereas larger file stamps are newer. Keep
        // undated items last within each group in both directions.
        rows.sort_by_cached_key(|&i| {
            let e = &entries[i];
            let rank = if sort == 1 {
                e["modified"].as_u64().map(|v| u64::MAX - v)
            } else {
                e.get("recentIndex").map_or(Some(i as u64), Value::as_u64)
            };
            let key = if reverse { rank.map(|v| u64::MAX - v) } else { rank };
            (group(i), key.is_none(), key)
        });
    }
    rows
}

fn format_date(entry: &Value, lang: Locale, now: i32) -> String {
    let Some([y, m, d, h, minute]) = local(entry) else { return "—".into() };
    let date = match now - day(y, m, d) {
        0 => lang.text("今天|Today").to_owned(),
        1 => lang.text("昨天|Yesterday").to_owned(),
        _ => format!("{y:04}-{m:02}-{d:02}"),
    };
    format!("{date} {h:02}:{minute:02}")
}

pub(in crate::ui) fn when(entry: &Value, lang: Locale) -> String {
    format_date(entry, lang, today())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn local_history_ranges_include_today_and_cross_leap_and_year_boundaries() {
        let now = day(2024, 3, 1);
        let today = json!({"modifiedLocal":[2024,3,1,0,4]});
        let leap = json!({"modifiedLocal":[2024,2,29,23,57]});
        assert_eq!(format_date(&today, false.into(), now), "今天 00:04");
        assert_eq!(format_date(&leap, true.into(), now), "Yesterday 23:57");
        assert_eq!(format_date(&leap, false.into(), now + 1), "2024-02-29 23:57");
        assert_eq!(when(&Value::Null, true.into()), "—");
        assert_eq!(day(2025, 1, 1) - day(2024, 12, 31), 1);
        assert_eq!(day(2100, 3, 1) - day(2100, 2, 28), 1);
        for (filter, n) in [(1, 7), (2, 30)] {
            assert!(included(&today, filter, now));
            assert!(included(&leap, filter, now + n - 2));
            assert!(!included(&leap, filter, now + n - 1));
            assert!(!included(&today, filter, now - 1));
            assert!(!included(&json!({"missing":true}), filter, now));
        }
    }

    #[test]
    fn order_preserves_source_ids_pin_groups_search_and_unknown_dates() {
        let entries = [
            json!({"pinned":true,"title":"Zoo","modified":5,"recentIndex":2}),
            json!({"pinned":true,"name":"beta","modified":3,"recentIndex":1}),
            json!({"title":"Alpha","modified":6,"recentIndex":0}),
            json!({"title":"Moved","missing":true,"recentIndex":null}),
        ];
        let rows = |f, s, r, p| order(&entries, 0..entries.len(), f, s, r, p);
        assert_eq!(rows(0, 0, false, true), [1, 0, 2, 3]);
        assert_eq!(rows(0, 0, false, false), [2, 1, 0, 3]);
        assert_eq!(rows(0, 0, true, true), [0, 1, 2, 3]);
        assert_eq!(rows(0, 1, false, true), [0, 1, 2, 3]);
        assert_eq!(rows(0, 1, true, true), [1, 0, 2, 3]);
        assert_eq!(rows(0, 1, true, false), [1, 0, 2, 3]);
        assert_eq!(rows(0, 2, false, false), [2, 1, 3, 0]);
        assert_eq!(rows(0, 2, true, true), [0, 1, 3, 2]);
        assert_eq!(rows(3, 2, false, false), [1, 0]);
        assert_eq!(rows(4, 0, false, true), [3]);
        assert_eq!(order(&entries, [9, 0, 2], 0, 1, false, false), [2, 0]);
    }
}
