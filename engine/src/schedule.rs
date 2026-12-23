//! The schedule on which a server turns on and off by itself.

use chrono::{Datelike, Days, Duration, NaiveDateTime};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Schedule {
    /// Monday to Sunday: the days it turns on.
    pub days: [bool; 7],
    /// Minutes since midnight.
    pub on: u16,
    /// If it is less than `on`, it turns off in the early hours, the next day.
    pub off: u16,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Event {
    pub at: NaiveDateTime,
    pub on: bool,
}

impl Schedule {
    fn events(&self, now: NaiveDateTime) -> impl Iterator<Item = Event> {
        let length = (i64::from(self.off) - i64::from(self.on)).rem_euclid(24 * 60);
        let length = Duration::minutes(if length == 0 { 24 * 60 } else { length });
        let midnight = now.date().and_hms_opt(0, 0, 0).unwrap_or(now) - Days::new(8);
        (0..17)
            .map(move |d| midnight + Days::new(d))
            .filter(|day| self.days[day.weekday().num_days_from_monday() as usize])
            .map(|day| day + Duration::minutes(self.on.into()))
            .flat_map(move |on| [Event { at: on, on: true }, Event { at: on + length, on: false }])
    }

    /// The last thing that should have happened. If it turns on right as it turns off, turning on
    /// wins.
    pub fn last(&self, now: NaiveDateTime) -> Option<Event> {
        self.events(now).filter(|e| e.at <= now).max_by_key(|e| (e.at, e.on))
    }

    pub fn next(&self, now: NaiveDateTime) -> Option<Event> {
        self.events(now).filter(|e| e.at > now).min_by_key(|e| (e.at, !e.on))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
        // December 21, 2026 is a Monday.
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap().and_hms_opt(hour, minute, 0).unwrap()
    }

    #[test]
    fn crosses_midnight() {
        // Friday and Saturday, from 19:00 to 01:00.
        let s = Schedule { days: [false, false, false, false, true, true, false], on: 19 * 60, off: 60 };
        assert_eq!(s.last(at(25, 18, 59)), Some(Event { at: at(20, 1, 0), on: false }));
        assert_eq!(s.last(at(25, 19, 0)), Some(Event { at: at(25, 19, 0), on: true }));
        assert_eq!(s.last(at(26, 0, 30)), Some(Event { at: at(25, 19, 0), on: true }));
        assert_eq!(s.last(at(26, 1, 0)), Some(Event { at: at(26, 1, 0), on: false }));
        assert_eq!(s.next(at(26, 1, 0)), Some(Event { at: at(26, 19, 0), on: true }));
        assert_eq!(s.next(at(27, 12, 0)), Some(Event { at: at(31, 23, 59) + Duration::minutes(19 * 60 + 1), on: true }));
    }

    #[test]
    fn no_days_does_nothing_and_all_day_never_turns_off() {
        let never = Schedule { days: [false; 7], on: 0, off: 0 };
        assert_eq!((never.last(at(21, 9, 0)), never.next(at(21, 9, 0))), (None, None));
        let always = Schedule { days: [true; 7], on: 0, off: 0 };
        assert!(always.last(at(21, 0, 0)).unwrap().on);
    }
}
