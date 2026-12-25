# `time`

```fire
import("time") as time;
```

Times are `int` **milliseconds since the Unix epoch** (1970-01-01T00:00:00Z),
negative before it. Every date is in **UTC**: the Rust std has no time zone
database, so there are no local times.

To sleep, use `threads:sleep(ms)`, which lets the other threads run.

## Clock

| Function          | Result                                                                    |
|-------------------|---------------------------------------------------------------------------|
| `now_ms()`        | the current time in ms (negative if the system clock is before 1970)      |
| `monotonic_ns()`  | nanoseconds since a fixed instant; never goes back, only for measuring intervals |

```fire
const start = time:monotonic_ns();
work();
io:println("took", (time:monotonic_ns() - start) / 1000000, "ms");
```

## Dates

`time:Date` has `int` fields `year`, `month` (1–12), `day`, `hour`,
`minute`, `second`, `millisecond`, `weekday` (ISO: 1 is Monday, 7 is
Sunday) and `yearday` (1–366).

| Function            | Result                                                                     |
|---------------------|----------------------------------------------------------------------------|
| `date(ms)`          | the `time:Date` of `ms`                                                    |
| `from_date(d)`      | the ms of a date: a `time:Date`, or any object with the same date fields (`weekday` and `yearday` are ignored). Every field is checked: February 31st is an error, and so is a year beyond ±100,000,000 |
| `format(ms, pattern)` | `ms` formatted with the directives below; an unknown one is an error    |
| `iso(ms)`           | `"2026-12-21T13:13:26.000Z"`                                               |
| `parse_iso(s)`      | the ms of exactly `YYYY-MM-DDTHH:MM:SS[.mmm]Z`, or `nil`                   |

| Directive | Meaning                         |
|-----------|---------------------------------|
| `%Y`      | year, at least 4 digits         |
| `%m`      | month, 2 digits                 |
| `%d`      | day, 2 digits                   |
| `%H`      | hour, 2 digits                  |
| `%M`      | minute, 2 digits                |
| `%S`      | second, 2 digits                |
| `%L`      | millisecond, 3 digits           |
| `%u`      | ISO weekday, 1 to 7             |
| `%j`      | day of the year, 3 digits       |
| `%%`      | a `%`                           |

```fire
const d = time:date(0);
io:println(d.year, d.month, d.day, d.weekday);   // 1970 1 1 4 (a Thursday)

io:println(time:format(0, "%d/%m/%Y %H:%M"));     // 01/01/1970 00:00
io:println(time:parse_iso("1970-01-02T00:00:00Z")); // 86400000
```

Dates use the proleptic Gregorian calendar (Howard Hinnant's algorithms),
so they work before 1970 and handle leap years (1900 is not one, 2000 is).
