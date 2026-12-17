use jiff::Timestamp;
use jiff::tz::Offset;
use serde::Serializer;

fn fraction_digits(timestamp: Timestamp) -> usize {
    // jiff prints the shortest fraction, stored submissions and queues have 3, 6 or 9 digits.
    let nanoseconds = timestamp.subsec_nanosecond();
    if nanoseconds == 0 {
        0
    } else if nanoseconds % 1_000_000 == 0 {
        3
    } else if nanoseconds % 1_000 == 0 {
        6
    } else {
        9
    }
}

fn to_string_with_z(timestamp: Timestamp) -> String {
    let digits = fraction_digits(timestamp);
    format!("{timestamp:.digits$}")
}

pub fn to_string_with_utc_offset(timestamp: Timestamp) -> String {
    let digits = fraction_digits(timestamp);
    format!("{:.digits$}", timestamp.display_with_offset(Offset::UTC))
}

pub fn serialize<S: Serializer>(timestamp: &Timestamp, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&to_string_with_z(*timestamp))
}

pub fn serialize_optional<S: Serializer>(
    timestamp: &Option<Timestamp>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match timestamp {
        Some(timestamp) => serializer.serialize_some(&to_string_with_z(*timestamp)),
        None => serializer.serialize_none(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use uuid::Uuid;

    use super::*;
    use crate::submission::Submission;

    const AUGUST_14_2026_NOON_UTC: i64 = 1_786_708_800;

    fn at(nanoseconds: i32) -> Timestamp {
        Timestamp::new(AUGUST_14_2026_NOON_UTC, nanoseconds).unwrap()
    }

    fn serialized_started_at(started_at: Timestamp) -> Value {
        let mut submission = Submission::new(Uuid::new_v4(), 1);
        submission.started_at = Some(started_at);
        serde_json::to_value(&submission).unwrap()["started_at"].clone()
    }

    fn parsed_started_at(text: &str) -> Timestamp {
        let mut submission = serde_json::to_value(Submission::new(Uuid::new_v4(), 1)).unwrap();
        submission["started_at"] = json!(text);
        serde_json::from_value::<Submission>(submission)
            .unwrap()
            .started_at
            .unwrap()
    }

    #[test]
    fn serialized_fraction_pads_to_three_six_or_nine_digits() {
        assert_eq!(serialized_started_at(at(0)), json!("2026-08-14T12:00:00Z"));
        assert_eq!(
            serialized_started_at(at(100_000_000)),
            json!("2026-08-14T12:00:00.100Z")
        );
        assert_eq!(
            serialized_started_at(at(123_400_000)),
            json!("2026-08-14T12:00:00.123400Z")
        );
        assert_eq!(
            serialized_started_at(at(123_456_780)),
            json!("2026-08-14T12:00:00.123456780Z")
        );
        assert_eq!(
            serialized_started_at(at(123_456_789)),
            json!("2026-08-14T12:00:00.123456789Z")
        );
    }

    #[test]
    fn optional_timestamps_serialize_as_string_or_null() {
        let mut submission = Submission::new(Uuid::new_v4(), 1);
        assert_eq!(
            serde_json::to_value(&submission).unwrap()["completed_at"],
            Value::Null
        );

        submission.completed_at = Some(at(500_000_000));
        assert_eq!(
            serde_json::to_value(&submission).unwrap()["completed_at"],
            json!("2026-08-14T12:00:00.500Z")
        );
    }

    #[test]
    fn missing_optional_timestamp_parses_as_none() {
        let mut submission = serde_json::to_value(Submission::new(Uuid::new_v4(), 1)).unwrap();
        submission.as_object_mut().unwrap().remove("completed_at");
        let parsed: Submission = serde_json::from_value(submission).unwrap();
        assert_eq!(parsed.completed_at, None);
    }

    #[test]
    fn utc_offset_string_keeps_padding_and_spells_out_offset() {
        assert_eq!(
            to_string_with_utc_offset(at(0)),
            "2026-08-14T12:00:00+00:00"
        );
        assert_eq!(
            to_string_with_utc_offset(at(120_000_000)),
            "2026-08-14T12:00:00.120+00:00"
        );
        assert_eq!(
            to_string_with_utc_offset(at(123_456_789)),
            "2026-08-14T12:00:00.123456789+00:00"
        );
    }

    #[test]
    fn timestamps_clients_send_parse() {
        let cases = [
            ("2026-08-14T12:00:00Z", at(0)),
            ("2026-08-14T12:00:00.123Z", at(123_000_000)),
            ("2026-08-14T12:00:00.123456Z", at(123_456_000)),
            ("2026-08-14T12:00:00.123456789Z", at(123_456_789)),
            ("2026-08-14T12:00:00.123456789+00:00", at(123_456_789)),
            ("2026-08-14T14:00:00.5+02:00", at(500_000_000)),
            ("2026-08-14T07:00:00-0500", at(0)),
            ("2026-08-14 12:00:00Z", at(0)),
            ("2026-08-14t12:00:00z", at(0)),
        ];
        for (text, expected) in cases {
            assert_eq!(parsed_started_at(text), expected, "{text}");
        }
    }

    #[test]
    fn timestamp_without_offset_is_rejected() {
        let mut submission = serde_json::to_value(Submission::new(Uuid::new_v4(), 1)).unwrap();
        submission["started_at"] = json!("2026-08-14T12:00:00");
        assert!(serde_json::from_value::<Submission>(submission).is_err());
    }
}
