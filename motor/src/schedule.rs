//! El horario en que un servidor se enciende y se apaga solo.

use chrono::{Datelike, Days, Duration, NaiveDateTime};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Schedule {
    /// De lunes a domingo: los días en que se enciende.
    pub days: [bool; 7],
    /// Minutos desde medianoche.
    pub on: u16,
    /// Si es menor que `on`, se apaga de madrugada, al día siguiente.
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

    /// Lo último que debió pasar. Si se enciende justo al apagarse, gana encender.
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
        // El 21 de diciembre de 2026 es lunes.
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap().and_hms_opt(hour, minute, 0).unwrap()
    }

    #[test]
    fn cruza_la_medianoche() {
        // Viernes y sábado, de 19:00 a 01:00.
        let s = Schedule { days: [false, false, false, false, true, true, false], on: 19 * 60, off: 60 };
        assert_eq!(s.last(at(25, 18, 59)), Some(Event { at: at(20, 1, 0), on: false }));
        assert_eq!(s.last(at(25, 19, 0)), Some(Event { at: at(25, 19, 0), on: true }));
        assert_eq!(s.last(at(26, 0, 30)), Some(Event { at: at(25, 19, 0), on: true }));
        assert_eq!(s.last(at(26, 1, 0)), Some(Event { at: at(26, 1, 0), on: false }));
        assert_eq!(s.next(at(26, 1, 0)), Some(Event { at: at(26, 19, 0), on: true }));
        assert_eq!(s.next(at(27, 12, 0)), Some(Event { at: at(31, 23, 59) + Duration::minutes(19 * 60 + 1), on: true }));
    }

    #[test]
    fn sin_dias_no_hace_nada_y_todo_el_dia_no_se_apaga() {
        let never = Schedule { days: [false; 7], on: 0, off: 0 };
        assert_eq!((never.last(at(21, 9, 0)), never.next(at(21, 9, 0))), (None, None));
        let always = Schedule { days: [true; 7], on: 0, off: 0 };
        assert!(always.last(at(21, 0, 0)).unwrap().on);
    }
}
