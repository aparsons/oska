// SPDX-License-Identifier: Apache-2.0
//! `std.time` named zones (spec #937, tickets #942 and #943): offsets,
//! abbreviations and daylight saving flags against the IANA database,
//! conversion both ways, gaps and folds, unknown names, and the pinned
//! zone data version. Every program also runs natively and must print the
//! same, which is the cross-backend check of ADR 0014; the platforms share
//! one generated data module, so they share every answer.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::assert_runs;

/// `zone unix_ms offset abbreviation dst`, produced from the system tz
/// database (Python's `zoneinfo`, release 2026e) for the instants of a
/// spread of zones: the epoch, transitions and the second either side of
/// them, years 2038 to 9999 (the repeating rule), and instants before 1970,
/// which use the offset at 1970 (ADR 0043).
const ROWS: &str = "\
America/Chicago 0 -21600 CST 0\n\
America/Chicago 489024000000 -18000 CDT 1\n\
America/Chicago 846399599000 -18000 CDT 1\n\
America/Chicago 1173600000000 -18000 CDT 1\n\
America/Chicago 1435622400000 -18000 CDT 1\n\
America/Chicago 1577836799000 -21600 CST 0\n\
America/Chicago 1772956799999 -21600 CST 0\n\
America/Chicago 1772956800000 -18000 CDT 1\n\
America/Chicago 1781524800000 -18000 CDT 1\n\
America/Chicago 1793516399999 -18000 CDT 1\n\
America/Chicago 1793516400000 -21600 CST 0\n\
America/Chicago 1795935964000 -21600 CST 0\n\
America/Chicago 2145913200000 -21600 CST 0\n\
America/Chicago 2161814400000 -18000 CDT 1\n\
America/Chicago 2525817600000 -21600 CST 0\n\
America/Chicago 4086547200000 -18000 CDT 1\n\
America/Chicago 4107542400000 -21600 CST 0\n\
America/Chicago 16749590400000 -18000 CDT 1\n\
America/Chicago 32519318400000 -18000 CDT 1\n\
America/Chicago 221846601600000 -21600 CST 0\n\
America/Chicago -5000000000000 -21600 CST 0\n\
America/Chicago -62135553600000 -21600 CST 0\n\
America/Chicago 253402257600000 -21600 CST 0\n\
America/New_York 0 -18000 EST 0\n\
America/New_York 489024000000 -14400 EDT 1\n\
America/New_York 846399599000 -18000 EST 0\n\
America/New_York 1173600000000 -14400 EDT 1\n\
America/New_York 1435622400000 -14400 EDT 1\n\
America/New_York 1577836799000 -18000 EST 0\n\
America/New_York 1772956799999 -14400 EDT 1\n\
America/New_York 1772956800000 -14400 EDT 1\n\
America/New_York 1781524800000 -14400 EDT 1\n\
America/New_York 1793516399999 -18000 EST 0\n\
America/New_York 1793516400000 -18000 EST 0\n\
America/New_York 1795935964000 -18000 EST 0\n\
America/New_York 2145913200000 -18000 EST 0\n\
America/New_York 2161814400000 -14400 EDT 1\n\
America/New_York 2525817600000 -18000 EST 0\n\
America/New_York 4086547200000 -14400 EDT 1\n\
America/New_York 4107542400000 -18000 EST 0\n\
America/New_York 16749590400000 -14400 EDT 1\n\
America/New_York 32519318400000 -14400 EDT 1\n\
America/New_York 221846601600000 -18000 EST 0\n\
America/New_York -5000000000000 -18000 EST 0\n\
America/New_York -62135553600000 -18000 EST 0\n\
America/New_York 253402257600000 -18000 EST 0\n\
Europe/London 0 3600 BST 0\n\
Europe/London 489024000000 3600 BST 1\n\
Europe/London 846399599000 0 GMT 0\n\
Europe/London 1173600000000 0 GMT 0\n\
Europe/London 1435622400000 3600 BST 1\n\
Europe/London 1577836799000 0 GMT 0\n\
Europe/London 1772956799999 0 GMT 0\n\
Europe/London 1772956800000 0 GMT 0\n\
Europe/London 1781524800000 3600 BST 1\n\
Europe/London 1793516399999 0 GMT 0\n\
Europe/London 1793516400000 0 GMT 0\n\
Europe/London 1795935964000 0 GMT 0\n\
Europe/London 2145913200000 0 GMT 0\n\
Europe/London 2161814400000 3600 BST 1\n\
Europe/London 2525817600000 0 GMT 0\n\
Europe/London 4086547200000 3600 BST 1\n\
Europe/London 4107542400000 0 GMT 0\n\
Europe/London 16749590400000 3600 BST 1\n\
Europe/London 32519318400000 3600 BST 1\n\
Europe/London 221846601600000 0 GMT 0\n\
Europe/London -5000000000000 3600 BST 0\n\
Europe/London -62135553600000 3600 BST 0\n\
Europe/London 253402257600000 0 GMT 0\n\
Europe/Paris 0 3600 CET 0\n\
Europe/Paris 489024000000 7200 CEST 1\n\
Europe/Paris 846399599000 3600 CET 0\n\
Europe/Paris 1173600000000 3600 CET 0\n\
Europe/Paris 1435622400000 7200 CEST 1\n\
Europe/Paris 1577836799000 3600 CET 0\n\
Europe/Paris 1772956799999 3600 CET 0\n\
Europe/Paris 1772956800000 3600 CET 0\n\
Europe/Paris 1781524800000 7200 CEST 1\n\
Europe/Paris 1793516399999 3600 CET 0\n\
Europe/Paris 1793516400000 3600 CET 0\n\
Europe/Paris 1795935964000 3600 CET 0\n\
Europe/Paris 2145913200000 3600 CET 0\n\
Europe/Paris 2161814400000 7200 CEST 1\n\
Europe/Paris 2525817600000 3600 CET 0\n\
Europe/Paris 4086547200000 7200 CEST 1\n\
Europe/Paris 4107542400000 3600 CET 0\n\
Europe/Paris 16749590400000 7200 CEST 1\n\
Europe/Paris 32519318400000 7200 CEST 1\n\
Europe/Paris 221846601600000 3600 CET 0\n\
Europe/Paris -5000000000000 3600 CET 0\n\
Europe/Paris -62135553600000 3600 CET 0\n\
Europe/Paris 253402257600000 3600 CET 0\n\
Asia/Kolkata 0 19800 IST 0\n\
Asia/Kolkata 489024000000 19800 IST 0\n\
Asia/Kolkata 846399599000 19800 IST 0\n\
Asia/Kolkata 1173600000000 19800 IST 0\n\
Asia/Kolkata 1435622400000 19800 IST 0\n\
Asia/Kolkata 1577836799000 19800 IST 0\n\
Asia/Kolkata 1772956799999 19800 IST 0\n\
Asia/Kolkata 1772956800000 19800 IST 0\n\
Asia/Kolkata 1781524800000 19800 IST 0\n\
Asia/Kolkata 1793516399999 19800 IST 0\n\
Asia/Kolkata 1793516400000 19800 IST 0\n\
Asia/Kolkata 1795935964000 19800 IST 0\n\
Asia/Kolkata 2145913200000 19800 IST 0\n\
Asia/Kolkata 2161814400000 19800 IST 0\n\
Asia/Kolkata 2525817600000 19800 IST 0\n\
Asia/Kolkata 4086547200000 19800 IST 0\n\
Asia/Kolkata 4107542400000 19800 IST 0\n\
Asia/Kolkata 16749590400000 19800 IST 0\n\
Asia/Kolkata 32519318400000 19800 IST 0\n\
Asia/Kolkata 221846601600000 19800 IST 0\n\
Asia/Kolkata -5000000000000 19800 IST 0\n\
Asia/Kolkata -62135553600000 19800 IST 0\n\
Asia/Kolkata 253402257600000 19800 IST 0\n\
Asia/Kathmandu 0 19800 +0530 0\n\
Asia/Kathmandu 489024000000 19800 +0530 0\n\
Asia/Kathmandu 846399599000 20700 +0545 0\n\
Asia/Kathmandu 1173600000000 20700 +0545 0\n\
Asia/Kathmandu 1435622400000 20700 +0545 0\n\
Asia/Kathmandu 1577836799000 20700 +0545 0\n\
Asia/Kathmandu 1772956799999 20700 +0545 0\n\
Asia/Kathmandu 1772956800000 20700 +0545 0\n\
Asia/Kathmandu 1781524800000 20700 +0545 0\n\
Asia/Kathmandu 1793516399999 20700 +0545 0\n\
Asia/Kathmandu 1793516400000 20700 +0545 0\n\
Asia/Kathmandu 1795935964000 20700 +0545 0\n\
Asia/Kathmandu 2145913200000 20700 +0545 0\n\
Asia/Kathmandu 2161814400000 20700 +0545 0\n\
Asia/Kathmandu 2525817600000 20700 +0545 0\n\
Asia/Kathmandu 4086547200000 20700 +0545 0\n\
Asia/Kathmandu 4107542400000 20700 +0545 0\n\
Asia/Kathmandu 16749590400000 20700 +0545 0\n\
Asia/Kathmandu 32519318400000 20700 +0545 0\n\
Asia/Kathmandu 221846601600000 20700 +0545 0\n\
Asia/Kathmandu -5000000000000 19800 +0530 0\n\
Asia/Kathmandu -62135553600000 19800 +0530 0\n\
Asia/Kathmandu 253402257600000 20700 +0545 0\n\
Australia/Lord_Howe 0 36000 AEST 0\n\
Australia/Lord_Howe 489024000000 37800 +1030 0\n\
Australia/Lord_Howe 846399599000 39600 +11 1\n\
Australia/Lord_Howe 1173600000000 39600 +11 1\n\
Australia/Lord_Howe 1435622400000 37800 +1030 0\n\
Australia/Lord_Howe 1577836799000 39600 +11 1\n\
Australia/Lord_Howe 1772956799999 39600 +11 1\n\
Australia/Lord_Howe 1772956800000 39600 +11 1\n\
Australia/Lord_Howe 1781524800000 37800 +1030 0\n\
Australia/Lord_Howe 1793516399999 39600 +11 1\n\
Australia/Lord_Howe 1793516400000 39600 +11 1\n\
Australia/Lord_Howe 1795935964000 39600 +11 1\n\
Australia/Lord_Howe 2145913200000 39600 +11 1\n\
Australia/Lord_Howe 2161814400000 37800 +1030 0\n\
Australia/Lord_Howe 2525817600000 39600 +11 1\n\
Australia/Lord_Howe 4086547200000 37800 +1030 0\n\
Australia/Lord_Howe 4107542400000 39600 +11 1\n\
Australia/Lord_Howe 16749590400000 39600 +11 1\n\
Australia/Lord_Howe 32519318400000 37800 +1030 0\n\
Australia/Lord_Howe 221846601600000 39600 +11 1\n\
Australia/Lord_Howe -5000000000000 36000 AEST 0\n\
Australia/Lord_Howe -62135553600000 36000 AEST 0\n\
Australia/Lord_Howe 253402257600000 39600 +11 1\n\
Pacific/Chatham 0 45900 +1245 0\n\
Pacific/Chatham 489024000000 45900 +1245 0\n\
Pacific/Chatham 846399599000 49500 +1345 1\n\
Pacific/Chatham 1173600000000 49500 +1345 1\n\
Pacific/Chatham 1435622400000 45900 +1245 0\n\
Pacific/Chatham 1577836799000 49500 +1345 1\n\
Pacific/Chatham 1772956799999 49500 +1345 1\n\
Pacific/Chatham 1772956800000 49500 +1345 1\n\
Pacific/Chatham 1781524800000 45900 +1245 0\n\
Pacific/Chatham 1793516399999 49500 +1345 1\n\
Pacific/Chatham 1793516400000 49500 +1345 1\n\
Pacific/Chatham 1795935964000 49500 +1345 1\n\
Pacific/Chatham 2145913200000 49500 +1345 1\n\
Pacific/Chatham 2161814400000 45900 +1245 0\n\
Pacific/Chatham 2525817600000 49500 +1345 1\n\
Pacific/Chatham 4086547200000 45900 +1245 0\n\
Pacific/Chatham 4107542400000 49500 +1345 1\n\
Pacific/Chatham 16749590400000 49500 +1345 1\n\
Pacific/Chatham 32519318400000 45900 +1245 0\n\
Pacific/Chatham 221846601600000 49500 +1345 1\n\
Pacific/Chatham -5000000000000 45900 +1245 0\n\
Pacific/Chatham -62135553600000 45900 +1245 0\n\
Asia/Tokyo 0 32400 JST 0\n\
Asia/Tokyo 489024000000 32400 JST 0\n\
Asia/Tokyo 846399599000 32400 JST 0\n\
Asia/Tokyo 1173600000000 32400 JST 0\n\
Asia/Tokyo 1435622400000 32400 JST 0\n\
Asia/Tokyo 1577836799000 32400 JST 0\n\
Asia/Tokyo 1772956799999 32400 JST 0\n\
Asia/Tokyo 1772956800000 32400 JST 0\n\
Asia/Tokyo 1781524800000 32400 JST 0\n\
Asia/Tokyo 1793516399999 32400 JST 0\n\
Asia/Tokyo 1793516400000 32400 JST 0\n\
Asia/Tokyo 1795935964000 32400 JST 0\n\
Asia/Tokyo 2145913200000 32400 JST 0\n\
Asia/Tokyo 2161814400000 32400 JST 0\n\
Asia/Tokyo 2525817600000 32400 JST 0\n\
Asia/Tokyo 4086547200000 32400 JST 0\n\
Asia/Tokyo 4107542400000 32400 JST 0\n\
Asia/Tokyo 16749590400000 32400 JST 0\n\
Asia/Tokyo 32519318400000 32400 JST 0\n\
Asia/Tokyo 221846601600000 32400 JST 0\n\
Asia/Tokyo -5000000000000 32400 JST 0\n\
Asia/Tokyo -62135553600000 32400 JST 0\n\
Asia/Tokyo 253402257600000 32400 JST 0\n\
Africa/Cairo 0 7200 EET 0\n\
Africa/Cairo 489024000000 10800 EEST 1\n\
Africa/Cairo 846399599000 7200 EET 0\n\
Africa/Cairo 1173600000000 7200 EET 0\n\
Africa/Cairo 1435622400000 7200 EET 0\n\
Africa/Cairo 1577836799000 7200 EET 0\n\
Africa/Cairo 1772956799999 7200 EET 0\n\
Africa/Cairo 1772956800000 7200 EET 0\n\
Africa/Cairo 1781524800000 10800 EEST 1\n\
Africa/Cairo 1793516399999 7200 EET 0\n\
Africa/Cairo 1793516400000 7200 EET 0\n\
Africa/Cairo 1795935964000 7200 EET 0\n\
Africa/Cairo 2145913200000 7200 EET 0\n\
Africa/Cairo 2161814400000 10800 EEST 1\n\
Africa/Cairo 2525817600000 7200 EET 0\n\
Africa/Cairo 4086547200000 10800 EEST 1\n\
Africa/Cairo 4107542400000 7200 EET 0\n\
Africa/Cairo 16749590400000 10800 EEST 1\n\
Africa/Cairo 32519318400000 10800 EEST 1\n\
Africa/Cairo 221846601600000 7200 EET 0\n\
Africa/Cairo -5000000000000 7200 EET 0\n\
Africa/Cairo -62135553600000 7200 EET 0\n\
Africa/Cairo 253402257600000 7200 EET 0\n\
Europe/Moscow 0 10800 MSK 0\n\
Europe/Moscow 489024000000 14400 MSD 1\n\
Europe/Moscow 846399599000 10800 MSK 0\n\
Europe/Moscow 1173600000000 10800 MSK 0\n\
Europe/Moscow 1435622400000 10800 MSK 0\n\
Europe/Moscow 1577836799000 10800 MSK 0\n\
Europe/Moscow 1772956799999 10800 MSK 0\n\
Europe/Moscow 1772956800000 10800 MSK 0\n\
Europe/Moscow 1781524800000 10800 MSK 0\n\
Europe/Moscow 1793516399999 10800 MSK 0\n\
Europe/Moscow 1793516400000 10800 MSK 0\n\
Europe/Moscow 1795935964000 10800 MSK 0\n\
Europe/Moscow 2145913200000 10800 MSK 0\n\
Europe/Moscow 2161814400000 10800 MSK 0\n\
Europe/Moscow 2525817600000 10800 MSK 0\n\
Europe/Moscow 4086547200000 10800 MSK 0\n\
Europe/Moscow 4107542400000 10800 MSK 0\n\
Europe/Moscow 16749590400000 10800 MSK 0\n\
Europe/Moscow 32519318400000 10800 MSK 0\n\
Europe/Moscow 221846601600000 10800 MSK 0\n\
Europe/Moscow -5000000000000 10800 MSK 0\n\
Europe/Moscow -62135553600000 10800 MSK 0\n\
Europe/Moscow 253402257600000 10800 MSK 0\n\
America/Sao_Paulo 0 -10800 -03 0\n\
America/Sao_Paulo 489024000000 -10800 -03 0\n\
America/Sao_Paulo 846399599000 -7200 -02 1\n\
America/Sao_Paulo 1173600000000 -10800 -03 0\n\
America/Sao_Paulo 1435622400000 -10800 -03 0\n\
America/Sao_Paulo 1577836799000 -10800 -03 0\n\
America/Sao_Paulo 1772956799999 -10800 -03 0\n\
America/Sao_Paulo 1772956800000 -10800 -03 0\n\
America/Sao_Paulo 1781524800000 -10800 -03 0\n\
America/Sao_Paulo 1793516399999 -10800 -03 0\n\
America/Sao_Paulo 1793516400000 -10800 -03 0\n\
America/Sao_Paulo 1795935964000 -10800 -03 0\n\
America/Sao_Paulo 2145913200000 -10800 -03 0\n\
America/Sao_Paulo 2161814400000 -10800 -03 0\n\
America/Sao_Paulo 2525817600000 -10800 -03 0\n\
America/Sao_Paulo 4086547200000 -10800 -03 0\n\
America/Sao_Paulo 4107542400000 -10800 -03 0\n\
America/Sao_Paulo 16749590400000 -10800 -03 0\n\
America/Sao_Paulo 32519318400000 -10800 -03 0\n\
America/Sao_Paulo 221846601600000 -10800 -03 0\n\
America/Sao_Paulo -5000000000000 -10800 -03 0\n\
America/Sao_Paulo -62135553600000 -10800 -03 0\n\
America/Sao_Paulo 253402257600000 -10800 -03 0\n\
Pacific/Auckland 0 43200 NZST 0\n\
Pacific/Auckland 489024000000 43200 NZST 0\n\
Pacific/Auckland 846399599000 46800 NZDT 1\n\
Pacific/Auckland 1173600000000 46800 NZDT 1\n\
Pacific/Auckland 1435622400000 43200 NZST 0\n\
Pacific/Auckland 1577836799000 46800 NZDT 1\n\
Pacific/Auckland 1772956799999 46800 NZDT 1\n\
Pacific/Auckland 1772956800000 46800 NZDT 1\n\
Pacific/Auckland 1781524800000 43200 NZST 0\n\
Pacific/Auckland 1793516399999 46800 NZDT 1\n\
Pacific/Auckland 1793516400000 46800 NZDT 1\n\
Pacific/Auckland 1795935964000 46800 NZDT 1\n\
Pacific/Auckland 2145913200000 46800 NZDT 1\n\
Pacific/Auckland 2161814400000 43200 NZST 0\n\
Pacific/Auckland 2525817600000 46800 NZDT 1\n\
Pacific/Auckland 4086547200000 43200 NZST 0\n\
Pacific/Auckland 4107542400000 46800 NZDT 1\n\
Pacific/Auckland 16749590400000 46800 NZDT 1\n\
Pacific/Auckland 32519318400000 43200 NZST 0\n\
Pacific/Auckland 221846601600000 46800 NZDT 1\n\
Pacific/Auckland -5000000000000 43200 NZST 0\n\
Pacific/Auckland -62135553600000 43200 NZST 0\n\
America/St_Johns 0 -12600 NST 0\n\
America/St_Johns 489024000000 -9000 NDT 1\n\
America/St_Johns 846399599000 -12600 NST 0\n\
America/St_Johns 1173600000000 -9000 NDT 1\n\
America/St_Johns 1435622400000 -9000 NDT 1\n\
America/St_Johns 1577836799000 -12600 NST 0\n\
America/St_Johns 1772956799999 -9000 NDT 1\n\
America/St_Johns 1772956800000 -9000 NDT 1\n\
America/St_Johns 1781524800000 -9000 NDT 1\n\
America/St_Johns 1793516399999 -12600 NST 0\n\
America/St_Johns 1793516400000 -12600 NST 0\n\
America/St_Johns 1795935964000 -12600 NST 0\n\
America/St_Johns 2145913200000 -12600 NST 0\n\
America/St_Johns 2161814400000 -9000 NDT 1\n\
America/St_Johns 2525817600000 -12600 NST 0\n\
America/St_Johns 4086547200000 -9000 NDT 1\n\
America/St_Johns 4107542400000 -12600 NST 0\n\
America/St_Johns 16749590400000 -9000 NDT 1\n\
America/St_Johns 32519318400000 -9000 NDT 1\n\
America/St_Johns 221846601600000 -12600 NST 0\n\
America/St_Johns -5000000000000 -12600 NST 0\n\
America/St_Johns -62135553600000 -12600 NST 0\n\
America/St_Johns 253402257600000 -12600 NST 0\n\
UTC 0 0 UTC 0\n\
UTC 489024000000 0 UTC 0\n\
UTC 846399599000 0 UTC 0\n\
UTC 1173600000000 0 UTC 0\n\
UTC 1435622400000 0 UTC 0\n\
UTC 1577836799000 0 UTC 0\n\
UTC 1772956799999 0 UTC 0\n\
UTC 1772956800000 0 UTC 0\n\
UTC 1781524800000 0 UTC 0\n\
UTC 1793516399999 0 UTC 0\n\
UTC 1793516400000 0 UTC 0\n\
UTC 1795935964000 0 UTC 0\n\
UTC 2145913200000 0 UTC 0\n\
UTC 2161814400000 0 UTC 0\n\
UTC 2525817600000 0 UTC 0\n\
UTC 4086547200000 0 UTC 0\n\
UTC 4107542400000 0 UTC 0\n\
UTC 16749590400000 0 UTC 0\n\
UTC 32519318400000 0 UTC 0\n\
UTC 221846601600000 0 UTC 0\n\
UTC -5000000000000 0 UTC 0\n\
UTC -62135553600000 0 UTC 0\n\
UTC 253402257600000 0 UTC 0\n\
Pacific/Apia 0 -39600 -11 0\n\
Pacific/Apia 489024000000 -39600 -11 0\n\
Pacific/Apia 846399599000 -39600 -11 0\n\
Pacific/Apia 1173600000000 -39600 -11 0\n\
Pacific/Apia 1435622400000 46800 +13 0\n\
Pacific/Apia 1577836799000 50400 +14 1\n\
Pacific/Apia 1772956799999 46800 +13 0\n\
Pacific/Apia 1772956800000 46800 +13 0\n\
Pacific/Apia 1781524800000 46800 +13 0\n\
Pacific/Apia 1793516399999 46800 +13 0\n\
Pacific/Apia 1793516400000 46800 +13 0\n\
Pacific/Apia 1795935964000 46800 +13 0\n\
Pacific/Apia 2145913200000 46800 +13 0\n\
Pacific/Apia 2161814400000 46800 +13 0\n\
Pacific/Apia 2525817600000 46800 +13 0\n\
Pacific/Apia 4086547200000 46800 +13 0\n\
Pacific/Apia 4107542400000 46800 +13 0\n\
Pacific/Apia 16749590400000 46800 +13 0\n\
Pacific/Apia 32519318400000 46800 +13 0\n\
Pacific/Apia 221846601600000 46800 +13 0\n\
Pacific/Apia -5000000000000 -39600 -11 0\n\
Pacific/Apia -62135553600000 -39600 -11 0\n\
America/Caracas 0 -14400 -04 0\n\
America/Caracas 489024000000 -14400 -04 0\n\
America/Caracas 846399599000 -14400 -04 0\n\
America/Caracas 1173600000000 -14400 -04 0\n\
America/Caracas 1435622400000 -16200 -0430 0\n\
America/Caracas 1577836799000 -14400 -04 0\n\
America/Caracas 1772956799999 -14400 -04 0\n\
America/Caracas 1772956800000 -14400 -04 0\n\
America/Caracas 1781524800000 -14400 -04 0\n\
America/Caracas 1793516399999 -14400 -04 0\n\
America/Caracas 1793516400000 -14400 -04 0\n\
America/Caracas 1795935964000 -14400 -04 0\n\
America/Caracas 2145913200000 -14400 -04 0\n\
America/Caracas 2161814400000 -14400 -04 0\n\
America/Caracas 2525817600000 -14400 -04 0\n\
America/Caracas 4086547200000 -14400 -04 0\n\
America/Caracas 4107542400000 -14400 -04 0\n\
America/Caracas 16749590400000 -14400 -04 0\n\
America/Caracas 32519318400000 -14400 -04 0\n\
America/Caracas 221846601600000 -14400 -04 0\n\
America/Caracas -5000000000000 -14400 -04 0\n\
America/Caracas -62135553600000 -14400 -04 0\n\
America/Caracas 253402257600000 -14400 -04 0\n\
Asia/Tehran 0 12600 +0330 0\n\
Asia/Tehran 489024000000 12600 +0330 0\n\
Asia/Tehran 846399599000 12600 +0330 0\n\
Asia/Tehran 1173600000000 12600 +0330 0\n\
Asia/Tehran 1435622400000 16200 +0430 1\n\
Asia/Tehran 1577836799000 12600 +0330 0\n\
Asia/Tehran 1772956799999 12600 +0330 0\n\
Asia/Tehran 1772956800000 12600 +0330 0\n\
Asia/Tehran 1781524800000 12600 +0330 0\n\
Asia/Tehran 1793516399999 12600 +0330 0\n\
Asia/Tehran 1793516400000 12600 +0330 0\n\
Asia/Tehran 1795935964000 12600 +0330 0\n\
Asia/Tehran 2145913200000 12600 +0330 0\n\
Asia/Tehran 2161814400000 12600 +0330 0\n\
Asia/Tehran 2525817600000 12600 +0330 0\n\
Asia/Tehran 4086547200000 12600 +0330 0\n\
Asia/Tehran 4107542400000 12600 +0330 0\n\
Asia/Tehran 16749590400000 12600 +0330 0\n\
Asia/Tehran 32519318400000 12600 +0330 0\n\
Asia/Tehran 221846601600000 12600 +0330 0\n\
Asia/Tehran -5000000000000 12600 +0330 0\n\
Asia/Tehran -62135553600000 12600 +0330 0\n\
Asia/Tehran 253402257600000 12600 +0330 0\n\
";

fn main_with(body: &str) -> String {
    format!(
        "use std.time\n\nfn main(io: Stdout) -> Result<(), IoError> {{\n{body}\n    Ok(())\n}}\n"
    )
}

#[test]
fn offsets_abbreviations_and_dst_agree_with_the_iana_database() {
    let inputs: Vec<String> = ROWS
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            format!("\"{} {}\"", f[0], f[1])
        })
        .collect();
    let body = format!(
        r#"    let rows = [{}]
    for row in rows {{
        let parts = row.split(" ")
        let name = parts.at(0)
        let ms = parts.at(1).parse_int().unwrap_or(0)
        match time.zone(name) {{
            Ok(z) => {{
                match time.instant_from_millis(ms) {{
                    Ok(i) => {{
                        let off = z.offset_at(i).seconds()
                        let abbr = z.abbreviation_at(i)
                        let dst = if z.is_dst_at(i) {{ 1 }} else {{ 0 }}
                        io.println("{{name}} {{ms}} {{off}} {{abbr}} {{dst}}")?
                    }}
                    Err(x) => io.println("{{x.code}}")?
                }}
            }}
            Err(x) => io.println("{{x.code}}")?
        }}
    }}"#,
        inputs.join(", ")
    );
    assert_runs(&main_with(&body), &[], ROWS);
}

#[test]
fn a_spring_forward_gap_and_a_fall_back_fold_in_chicago() {
    let body = r#"    match time.zone("America/Chicago") {
        Ok(z) => {
            let cases = [[2026, 3, 8, 1, 59], [2026, 3, 8, 2, 0], [2026, 3, 8, 2, 30], [2026, 3, 8, 2, 59], [2026, 3, 8, 3, 0], [2026, 11, 1, 0, 59], [2026, 11, 1, 1, 0], [2026, 11, 1, 1, 30], [2026, 11, 1, 1, 59], [2026, 11, 1, 2, 0], [2026, 7, 4, 12, 0]]
            for c in cases {
                let date = time.Date.of(c.at(0), c.at(1), c.at(2)).unwrap_or(time.Date.epoch())
                let t = time.TimeOfDay.of(c.at(3), c.at(4), 0, 0).unwrap_or(time.TimeOfDay.midnight())
                let local = time.DateTime.of(date, t)
                let text = local.to_iso()
                match z.resolve(local) {
                    Ok(time.LocalResult.Single(i)) => {
                        let u = i.to_rfc3339()
                        io.println("{text} single {u}")?
                    }
                    Ok(time.LocalResult.Gap(a, b)) => {
                        let u = a.to_rfc3339()
                        let v = b.to_rfc3339()
                        io.println("{text} gap {u} {v}")?
                    }
                    Ok(time.LocalResult.Fold(a, b)) => {
                        let u = a.to_rfc3339()
                        let v = b.to_rfc3339()
                        io.println("{text} fold {u} {v}")?
                    }
                    Err(x) => io.println("{x.code}")?
                }
            }
        }
        Err(x) => io.println("{x.code}")?
    }"#;
    assert_runs(
        &main_with(body),
        &[],
        "2026-03-08T01:59:00.000 single 2026-03-08T07:59:00.000Z\n\
         2026-03-08T02:00:00.000 gap 2026-03-08T07:00:00.000Z 2026-03-08T08:00:00.000Z\n\
         2026-03-08T02:30:00.000 gap 2026-03-08T07:30:00.000Z 2026-03-08T08:30:00.000Z\n\
         2026-03-08T02:59:00.000 gap 2026-03-08T07:59:00.000Z 2026-03-08T08:59:00.000Z\n\
         2026-03-08T03:00:00.000 single 2026-03-08T08:00:00.000Z\n\
         2026-11-01T00:59:00.000 single 2026-11-01T05:59:00.000Z\n\
         2026-11-01T01:00:00.000 fold 2026-11-01T06:00:00.000Z 2026-11-01T07:00:00.000Z\n\
         2026-11-01T01:30:00.000 fold 2026-11-01T06:30:00.000Z 2026-11-01T07:30:00.000Z\n\
         2026-11-01T01:59:00.000 fold 2026-11-01T06:59:00.000Z 2026-11-01T07:59:00.000Z\n\
         2026-11-01T02:00:00.000 single 2026-11-01T08:00:00.000Z\n\
         2026-07-04T12:00:00.000 single 2026-07-04T17:00:00.000Z\n",
    );
}

#[test]
fn a_half_hour_daylight_saving_step_in_lord_howe() {
    // Lord Howe moves its clocks by 30 minutes: the gap and the fold are
    // 30 minutes long, not an hour.
    let body = r#"    match time.zone("Australia/Lord_Howe") {
        Ok(z) => {
            let cases = [[2026, 10, 4, 2, 15], [2026, 4, 5, 1, 45], [2026, 4, 5, 2, 15], [2026, 1, 15, 12, 0], [2026, 7, 15, 12, 0]]
            for c in cases {
                let date = time.Date.of(c.at(0), c.at(1), c.at(2)).unwrap_or(time.Date.epoch())
                let t = time.TimeOfDay.of(c.at(3), c.at(4), 0, 0).unwrap_or(time.TimeOfDay.midnight())
                let local = time.DateTime.of(date, t)
                let text = local.to_iso()
                match z.resolve(local) {
                    Ok(time.LocalResult.Single(i)) => {
                        let u = i.to_rfc3339()
                        io.println("{text} single {u}")?
                    }
                    Ok(time.LocalResult.Gap(a, b)) => {
                        let u = a.to_rfc3339()
                        let v = b.to_rfc3339()
                        io.println("{text} gap {u} {v}")?
                    }
                    Ok(time.LocalResult.Fold(a, b)) => {
                        let u = a.to_rfc3339()
                        let v = b.to_rfc3339()
                        io.println("{text} fold {u} {v}")?
                    }
                    Err(x) => io.println("{x.code}")?
                }
            }
        }
        Err(x) => io.println("{x.code}")?
    }"#;
    assert_runs(
        &main_with(body),
        &[],
        "2026-10-04T02:15:00.000 gap 2026-10-03T15:15:00.000Z 2026-10-03T15:45:00.000Z\n\
         2026-04-05T01:45:00.000 fold 2026-04-04T14:45:00.000Z 2026-04-04T15:15:00.000Z\n\
         2026-04-05T02:15:00.000 single 2026-04-04T15:45:00.000Z\n\
         2026-01-15T12:00:00.000 single 2026-01-15T01:00:00.000Z\n\
         2026-07-15T12:00:00.000 single 2026-07-15T01:30:00.000Z\n",
    );
}

#[test]
fn zones_with_no_daylight_saving_time_and_half_hour_offsets_resolve_to_one_instant() {
    let body = r#"    let names = ["Asia/Kolkata", "Asia/Kathmandu", "Asia/Tokyo", "UTC"]
    for name in names {
        match time.zone(name) {
            Ok(z) => {
                let local = time.DateTime.of(time.Date.of(2026, 6, 1).unwrap_or(time.Date.epoch()), time.TimeOfDay.of(12, 0, 0, 0).unwrap_or(time.TimeOfDay.midnight()))
                match z.resolve(local) {
                    Ok(time.LocalResult.Single(i)) => {
                        let u = i.to_rfc3339()
                        io.println("{name} {u}")?
                    }
                    Ok(time.LocalResult.Gap(a, b)) => io.println("gap")?
                    Ok(time.LocalResult.Fold(a, b)) => io.println("fold")?
                    Err(x) => io.println("{x.code}")?
                }
                match time.instant_from_millis(1780315200000) {
                    Ok(i) => {
                        match z.to_datetime(i) {
                            Ok(d) => {
                                let t = d.to_iso()
                                io.println("{t}")?
                            }
                            Err(x) => io.println("{x.code}")?
                        }
                    }
                    Err(x) => io.println("{x.code}")?
                }
            }
            Err(x) => io.println("{x.code}")?
        }
    }"#;
    assert_runs(
        &main_with(body),
        &[],
        "Asia/Kolkata 2026-06-01T06:30:00.000Z\n2026-06-01T17:30:00.000\nAsia/Kathmandu 2026-06-01T06:15:00.000Z\n2026-06-01T17:45:00.000\nAsia/Tokyo 2026-06-01T03:00:00.000Z\n2026-06-01T21:00:00.000\nUTC 2026-06-01T12:00:00.000Z\n2026-06-01T12:00:00.000\n",
    );
}

#[test]
fn an_unknown_zone_name_lists_the_closest_known_names() {
    let body = r#"    let names = ["America/Chicgo", "Europe/Pariss", "chicago", "Nowhere/Land", "", "America/Chicago|CST CDT", "America/Chicago\n", "AMERICA/CHICAGO"]
    for name in names {
        match time.zone(name) {
            Ok(z) => {
                let n = z.name()
                io.println("ok {n}")?
            }
            Err(x) => io.println("{x.message}")?
        }
    }
    match time.zone("US/Central") {
        Ok(z) => {
            let n = z.name()
            io.println("link {n}")?
        }
        Err(x) => io.println("{x.code}")?
    }
    match time.zone("America/Chicago") {
        Ok(z) => {
            let n = z.name()
            io.println("{n}")?
        }
        Err(x) => io.println("{x.code}")?
    }"#;
    assert_runs(
        &main_with(body),
        &[],
        "unknown time zone; did you mean one of: America/Chicago\n\
         unknown time zone; did you mean one of: Europe/Paris\n\
         unknown time zone; did you mean one of: America/Chicago\n\
         unknown time zone; use a name from the IANA time zone database, such as America/Chicago\n\
         unknown time zone; use a name from the IANA time zone database, such as America/Chicago\n\
         unknown time zone; did you mean one of: America/Chicago\n\
         unknown time zone; did you mean one of: America/Chicago\n\
         unknown time zone; did you mean one of: America/Chicago\n\
         link America/Chicago\nAmerica/Chicago\n",
    );
}

#[test]
fn the_zone_data_version_is_the_pinned_release() {
    let body = r#"    let v = time.zone_data_version()
    io.println("{v}")?"#;
    assert_runs(&main_with(body), &[], "2026e\n");
}

#[test]
fn zones_are_keys_of_a_map_and_compare_by_name() {
    let body = r#"    var seen: Map<time.Zone, Int> = Map.new()
    match time.zone("America/Chicago") {
        Ok(a) => {
            match time.zone("US/Central") {
                Ok(b) => {
                    seen.put(a, 1)
                    seen.put(b, 2)
                    let n = seen.len()
                    io.println("{n}")?
                }
                Err(x) => io.println("{x.code}")?
            }
        }
        Err(x) => io.println("{x.code}")?
    }"#;
    assert_runs(&main_with(body), &[], "1\n");
}

#[test]
fn the_ends_of_the_supported_years_in_a_zone() {
    let body = r#"    match time.zone("America/Chicago") {
        Ok(z) => {
            let first = time.instant_from_millis(-62135596800000).unwrap_or(time.Instant.epoch())
            match z.to_datetime(first) {
                Ok(d) => io.println("ok")?
                Err(x) => io.println("first {x.code}")?
            }
            let last = time.instant_from_millis(253402300799999).unwrap_or(time.Instant.epoch())
            match z.to_datetime(last) {
                Ok(d) => {
                    let t = d.to_iso()
                    io.println("{t}")?
                }
                Err(x) => io.println("last {x.code}")?
            }
            let local_first = time.DateTime.of(time.Date.of(1, 1, 1).unwrap_or(time.Date.epoch()), time.TimeOfDay.midnight())
            match z.resolve(local_first) {
                Ok(r) => io.println("ok")?
                Err(x) => io.println("local first {x.code}")?
            }
            let local_last = time.DateTime.of(time.Date.of(9999, 12, 31).unwrap_or(time.Date.epoch()), time.TimeOfDay.of(23, 0, 0, 0).unwrap_or(time.TimeOfDay.midnight()))
            match z.resolve(local_last) {
                Ok(r) => io.println("ok")?
                Err(x) => io.println("local last {x.code}")?
            }
        }
        Err(x) => io.println("{x.code}")?
    }"#;
    assert_runs(
        &main_with(body),
        &[],
        "first time.range\n9999-12-31T17:59:59.999\nok\nlocal last time.range\n",
    );
}

#[test]
fn a_zone_lookup_and_a_far_future_conversion_count_steps_and_end_under_max_steps() {
    // The lookup splits one line of the data and binary-searches it; the
    // far-future answer evaluates the repeating rule. Both are plain Oska,
    // so `--max-steps` (ADR 0021) stops them like any code, and the cost is
    // a few thousand steps, not a function of the year asked for.
    use oska_run::{run_with_limits, FakeHost, Limits};
    let src = main_with(
        r#"    match time.zone("America/Chicago") {
        Ok(z) => {
            let i = time.instant_from_millis(253402300799999).unwrap_or(time.Instant.epoch())
            let off = z.offset_at(i).seconds()
            io.println("{off}")?
        }
        Err(x) => io.println("{x.code}")?
    }"#,
    );
    let run = |max_steps| {
        run_with_limits(
            &src,
            &mut FakeHost::new(),
            &["prog.osk".to_string()],
            Limits {
                max_steps: Some(max_steps),
                ..Limits::NONE
            },
        )
    };
    let done = run(200_000);
    assert_eq!(done.panic.map(|p| p.code), None);
    assert_eq!(done.stdout, "-21600\n");
    let stopped = run(50);
    assert_eq!(stopped.panic.expect("the limit stops it").code, "P0038");
}
