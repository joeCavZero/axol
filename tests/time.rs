mod common;

use common::*;

fn time_ok(name: &str, body: &str) -> String {
    run_ok(name, &program(&["io", "time"], body))
}

fn time_err(name: &str, body: &str) -> String {
    run_err(name, &program(&["io", "time"], body))
}

const PRINT_DATE: &str = r#"
func show(d) {
    io:println(d.year, d.month, d.day, d.hour, d.minute, d.second, d.millisecond, d.weekday, d.yearday);
}
"#;

fn with_show(body: &str) -> String {
    let mut source = program(&["io", "time"], body);
    source.push_str(PRINT_DATE);
    source
}

#[test]
fn epoch_is_a_thursday() {
    let out = run_ok(
        "time_epoch",
        &with_show("show(time:date(0)); io:println(time:date(0) is time:Date);"),
    );

    assert_eq!(out, "1970 1 1 0 0 0 0 4 1\ntrue\n");
}

#[test]
fn negative_ms_are_before_1970() {
    let out = run_ok(
        "time_negative",
        &with_show("show(time:date(-1)); show(time:date(-86400000));"),
    );

    assert_eq!(
        out,
        "1969 12 31 23 59 59 999 3 365\n1969 12 31 0 0 0 0 3 365\n"
    );
}

#[test]
fn leap_years() {
    let out = run_ok(
        "time_leap",
        &with_show(
            r#"
            show(time:date(time:parse_iso("2024-02-29T06:30:00Z")));
            show(time:date(time:parse_iso("2024-12-31T00:00:00Z")));
            io:println(time:parse_iso("1900-02-29T00:00:00Z"), time:parse_iso("2000-02-29T00:00:00Z") != nil);
            "#,
        ),
    );

    assert_eq!(
        out,
        "2024 2 29 6 30 0 0 4 60\n\
         2024 12 31 0 0 0 0 2 366\n\
         nil true\n"
    );
}

#[test]
fn from_date_round_trips() {
    let out = time_ok(
        "time_round_trip",
        r#"
        for each x in [0, -1, 1, 951825600000, -2208988800000, 253402300799999, -62135596800000, 1798031606042] {
            io:print(time:from_date(time:date(x)) == x, "");
        }
        io:println();
        "#,
    );

    assert_eq!(out, "true true true true true true true true \n");
}

#[test]
fn from_date_accepts_date_like_objects() {
    let source = r#"
import("io") as io;
import("time") as time;

type Moment {
    var year: int;
    var month: int;
    var day: int;
    var hour: int;
    var minute: int;
    var second: int;
    var millisecond: int;
}

func main() {
    const m = Moment:{year = 1970, month = 1, day = 2, hour = 0, minute = 0, second = 1, millisecond = 5};
    io:println(time:from_date(m));
}
"#;

    assert_eq!(run_ok("time_from_object", source), "86401005\n");
}

#[test]
fn from_date_rejects_invalid_dates() {
    let err = time_err(
        "time_feb_31",
        "var d = time:date(0); d.month = 2; d.day = 31; time:from_date(d);",
    );
    assert!(
        err.contains("time:from_date() got an invalid date: day 31 is not in 1..28 for 1970-02"),
        "{err}"
    );

    let err = time_err(
        "time_hour_24",
        "var d = time:date(0); d.hour = 24; time:from_date(d);",
    );
    assert!(
        err.contains("time:from_date() got an invalid date: hour 24 is not in 0..23"),
        "{err}"
    );

    let err = time_err("time_from_int", "time:from_date(5);");
    assert!(
        err.contains("time:from_date() expected a time:Date"),
        "{err}"
    );
}

#[test]
fn format_directives() {
    let out = time_ok(
        "time_format",
        r#"
        io:println(time:format(1798031606042, "%Y-%m-%d %H:%M:%S.%L %u %j %%"));
        io:println(time:format(0, "day %j of %Y"));
        io:println(time:format(-62135596800000, "%Y-%m-%d"));
        "#,
    );

    assert_eq!(
        out,
        "2026-12-23 13:13:26.042 3 357 %\n\
         day 001 of 1970\n\
         0001-01-01\n"
    );
}

#[test]
fn format_rejects_unknown_directives() {
    let err = time_err("time_format_bad", r#"time:format(0, "%Q");"#);

    assert!(
        err.contains("time:format() unknown directive '%Q' (valid: %Y %m %d %H %M %S %L %u %j %%)"),
        "{err}"
    );
}

#[test]
fn iso_round_trip() {
    let out = time_ok(
        "time_iso",
        r#"
        io:println(time:iso(0), time:iso(1798031606042), time:iso(-1));
        io:println(time:parse_iso("2026-12-23T13:13:26.042Z"), time:parse_iso("2026-12-23T13:13:26Z"));
        io:println(time:parse_iso(time:iso(-123456789)) == -123456789);
        "#,
    );

    assert_eq!(
        out,
        "1970-01-01T00:00:00.000Z 2026-12-23T13:13:26.042Z 1969-12-31T23:59:59.999Z\n\
         1798031606042 1798031606000\n\
         true\n"
    );
}

#[test]
fn parse_iso_invalid_is_nil() {
    let out = time_ok(
        "time_iso_invalid",
        r#"
        for each s in ["", "2026-12-23", "2026-12-23T13:13:26", "2026-12-23 13:13:26Z", "2026-13-01T00:00:00Z", "2026-12-23T13:13:26.42Z", "2026-12-23T25:00:00Z", " 2026-12-23T13:13:26Z"] {
            io:print(time:parse_iso(s), "");
        }
        io:println();
        "#,
    );

    assert_eq!(out, "nil nil nil nil nil nil nil nil \n");
}

#[test]
fn clocks() {
    let out = time_ok(
        "time_clocks",
        r#"
        var last = time:monotonic_ns();
        var ok = true;
        var i = 0;

        while i < 1000 {
            const now = time:monotonic_ns();

            if now < last {
                ok = false;
            }

            last = now;
            i += 1;
        }

        io:println(ok, time:now_ms() > 1700000000000, time:now_ms() is int);
        "#,
    );

    assert_eq!(out, "true true true\n");
}
