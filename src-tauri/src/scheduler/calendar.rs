use std::path::Path;

use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveTime};
use tokio::time::Instant;

use crate::commands::report::ReportSchedule;
use crate::workday;

fn slot(schedule: &ReportSchedule, day: NaiveDate) -> Option<DateTime<Local>> {
    let time = NaiveTime::parse_from_str(&schedule.time_of_day, "%H:%M").ok()?;
    day.and_time(time).and_local_timezone(Local).earliest()
}

/// 用同一对挂钟/单调时钟快照计算下一次唤醒，保留亚秒精度，不提前触发。
pub(super) fn earliest_fire(
    schedules: &[ReportSchedule],
    now: DateTime<Local>,
    instant: Instant,
) -> Option<Instant> {
    let today = now.date_naive();
    schedules
        .iter()
        .filter(|s| s.enabled)
        .filter_map(|s| {
            let next = slot(s, today)
                .filter(|t| *t > now)
                .or_else(|| slot(s, today.succ_opt()?))?;
            Some(instant + (next - now).to_std().ok()?)
        })
        .min()
}

fn has_workday_in_week_with(monday: NaiveDate, is_workday: &dyn Fn(NaiveDate) -> bool) -> bool {
    (0..7).any(|i| is_workday(monday + chrono::Duration::days(i)))
}

pub(crate) fn work_week_start_with(
    today: NaiveDate,
    is_workday: &dyn Fn(NaiveDate) -> bool,
) -> NaiveDate {
    let monday = today - chrono::Duration::days(today.weekday().num_days_from_monday() as i64);
    let sunday_before = monday - chrono::Duration::days(1);
    if has_workday_in_week_with(monday, is_workday) && is_workday(sunday_before) {
        return sunday_before;
    }
    (0..7)
        .map(|i| monday + chrono::Duration::days(i))
        .find(|d| is_workday(*d))
        .unwrap_or(monday)
}

pub(crate) fn work_week_start(today: NaiveDate, cache_root: &Path) -> NaiveDate {
    work_week_start_with(today, &|d| workday::is_workday(d, cache_root))
}

pub(crate) fn is_work_week_last_day_with(
    today: NaiveDate,
    is_workday: &dyn Fn(NaiveDate) -> bool,
) -> bool {
    if !is_workday(today) {
        return false;
    }
    let dow = today.weekday().num_days_from_monday();
    if dow == 6 {
        let next_monday = today + chrono::Duration::days(1);
        return !has_workday_in_week_with(next_monday, is_workday);
    }
    for i in 1..=(6 - dow) {
        let d = today + chrono::Duration::days(i as i64);
        if !is_workday(d) {
            continue;
        }
        if i == 6 - dow {
            let next_monday = d + chrono::Duration::days(1);
            if has_workday_in_week_with(next_monday, is_workday) {
                continue;
            }
        }
        return false;
    }
    true
}

fn is_work_week_last_day(today: NaiveDate, cache_root: &Path) -> bool {
    is_work_week_last_day_with(today, &|d| workday::is_workday(d, cache_root))
}

pub(crate) fn daily_report_date(fire_date: NaiveDate, previous_day: bool) -> NaiveDate {
    if previous_day {
        fire_date - chrono::Duration::days(1)
    } else {
        fire_date
    }
}

pub(crate) fn daily_filters_allow(
    report_date: NaiveDate,
    weekdays_only: bool,
    chinese_workday_only: bool,
    is_workday: &dyn Fn(NaiveDate) -> bool,
) -> bool {
    if weekdays_only && report_date.weekday().num_days_from_monday() >= 5 {
        return false;
    }
    if chinese_workday_only && !is_workday(report_date) {
        return false;
    }
    true
}

/// 首次启动只补当前及上一分钟；任务串行执行期间按 (上次检查, 现在] 补跑，
/// 最多回溯一天。保留触发日期，避免跨午夜时生成了错误日期的日报。
pub(super) fn due_schedules<'a>(
    schedules: &'a [ReportSchedule],
    now: DateTime<Local>,
    previous: Option<DateTime<Local>>,
    cache_root: &Path,
) -> Vec<(&'a ReportSchedule, DateTime<Local>)> {
    let since = previous
        .filter(|t| *t <= now)
        .unwrap_or(now - chrono::Duration::minutes(2))
        .max(now - chrono::Duration::days(1));
    let mut due = Vec::new();
    for s in schedules.iter().filter(|s| s.enabled) {
        let last = s
            .last_run_at
            .and_then(|ts| DateTime::from_timestamp(ts, 0))
            .map(|dt| dt.with_timezone(&Local).date_naive());
        for day in since
            .date_naive()
            .iter_days()
            .take_while(|d| *d <= now.date_naive())
        {
            let Some(at) = slot(s, day) else { continue };
            if at <= since || at > now || last.is_some_and(|date| date >= day) {
                continue;
            }
            let allowed = if s.report_type == "weekly" {
                if s.weekly_workweek {
                    is_work_week_last_day(day, cache_root)
                } else {
                    day.weekday().number_from_monday() == s.weekly_end_weekday
                }
            } else {
                daily_filters_allow(
                    daily_report_date(day, s.previous_day),
                    s.weekdays_only,
                    s.chinese_workday_only,
                    &|d| workday::is_workday(d, cache_root),
                )
            };
            if allowed {
                due.push((s, at));
            }
        }
    }
    due.sort_by_key(|(_, at)| *at);
    due
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn schedule(time: &str) -> ReportSchedule {
        serde_json::from_value(serde_json::json!({"id":time,"projectIds":[],"timeOfDay":time}))
            .unwrap()
    }

    #[test]
    fn uses_local_date_and_does_not_run_early() {
        for hour in [0, 7, 23] {
            let now = Local.with_ymd_and_hms(2026, 12, 12, hour, 30, 30).unwrap();
            let mut item = schedule(&format!("{hour:02}:30"));
            let root = Path::new(".");
            assert!(due_schedules(
                &[item.clone()],
                now - chrono::Duration::minutes(1),
                None,
                root
            )
            .is_empty());
            assert_eq!(due_schedules(&[item.clone()], now, None, root).len(), 1);
            item.last_run_at = Some(now.timestamp() - 20);
            assert!(due_schedules(&[item], now, None, root).is_empty());
        }
    }

    #[test]
    fn serial_work_catches_up_once_even_across_midnight() {
        let start = Local.with_ymd_and_hms(2026, 12, 12, 23, 56, 30).unwrap();
        let finish = start + chrono::Duration::minutes(7);
        let schedules = [schedule("00:01"), schedule("23:59"), schedule("00:04")];
        let root = Path::new(".");
        let due = due_schedules(&schedules, finish, Some(start), root);
        assert_eq!(due.len(), 2);
        assert_eq!(due[0].1.date_naive(), start.date_naive());
        assert_eq!(due[1].0.id, "00:01");
        assert!(due_schedules(&schedules, finish, Some(finish), root).is_empty());
        let instant = Instant::now();
        assert_eq!(
            earliest_fire(&schedules, finish, instant).unwrap() - instant,
            std::time::Duration::from_secs(30)
        );
    }
}
