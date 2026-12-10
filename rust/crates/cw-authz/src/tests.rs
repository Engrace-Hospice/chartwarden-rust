//! AT-M02-01. Test names mirror upstream `packages/auth/__tests__/rbac-resolve.test.ts` and
//! `platform-reserved-roles.test.ts` where a case exists there.

use super::*;
use chrono::TimeZone;

fn at_ms(ms: i64) -> DateTime<Utc> {
    Utc.timestamp_millis_opt(ms).single().unwrap_or_default()
}

fn grant(
    role_key: &str,
    enabled: bool,
    expires_at: Option<DateTime<Utc>>,
    keys: &[&str],
) -> RoleGrant {
    RoleGrant {
        role_key: role_key.into(),
        enabled,
        expires_at,
        permission_keys: keys.iter().map(|k| (*k).to_owned()).collect(),
    }
}

fn org_a() -> Option<Uuid> {
    Some(Uuid::from_u128(0xa))
}

// ---- rbac-resolve.test.ts: "resolveEffectivePermissions (the §2.2 fold)" ----

#[test]
fn unions_the_permission_keys_of_every_active_grant() {
    let p = resolve_effective_permissions(
        &[
            grant("seed", true, None, &["patient.read", "encounter.read"]),
            grant(
                "scheduler",
                true,
                None,
                &["schedule.manage", "patient.read"],
            ),
        ],
        at_ms(0),
    );
    assert_eq!(
        p.into_iter().collect::<Vec<_>>(),
        ["encounter.read", "patient.read", "schedule.manage"]
    );
}

#[test]
fn a_disabled_role_contributes_nothing() {
    let p =
        resolve_effective_permissions(&[grant("seed", false, None, &["role.manage"])], at_ms(0));
    assert!(p.is_empty());
}

// ---- rbac-resolve.test.ts: "§7.2 — on-call elevation is time-bound" ----

#[test]
fn grants_during_the_window_and_denies_one_minute_after_it_closes() {
    let shift_end = 60 * 60 * 1000;
    let oncall = [grant(
        "triage_oncall",
        true,
        Some(at_ms(shift_end)),
        &["patient.read"],
    )];
    assert!(
        resolve_effective_permissions(&oncall, at_ms(shift_end - 60_000)).contains("patient.read")
    );
    assert!(
        !resolve_effective_permissions(&oncall, at_ms(shift_end + 60_000)).contains("patient.read")
    );
}

// ---- M02 edge cases (upstream has no direct test; behaviour follows resolve.ts) ----

#[test]
fn expiry_exactly_at_now_is_excluded_and_one_ms_before_expiry_is_included() {
    let g = [grant("x", true, Some(at_ms(10_000)), &["k"])];
    assert!(
        resolve_effective_permissions(&g, at_ms(10_000)).is_empty(),
        "expires_at <= now drops"
    );
    assert!(resolve_effective_permissions(&g, at_ms(9_999)).contains("k"));
}

#[test]
fn expiry_compares_at_millisecond_precision_like_a_js_date() {
    // expires_at = 10.000900 s, now = 10.000100 s: same millisecond, so upstream's Date math excludes it.
    let exp = Utc.timestamp_opt(10, 900_000).single().unwrap_or_default();
    let now = Utc.timestamp_opt(10, 100_000).single().unwrap_or_default();
    assert!(resolve_effective_permissions(&[grant("x", true, Some(exp), &["k"])], now).is_empty());
}

#[test]
fn a_disabled_role_with_a_future_expiry_still_contributes_nothing() {
    let p =
        resolve_effective_permissions(&[grant("x", false, Some(at_ms(99_999)), &["k"])], at_ms(0));
    assert!(p.is_empty());
}

#[test]
fn duplicate_keys_across_grants_appear_once() {
    let p = resolve_effective_permissions(
        &[
            grant("a", true, None, &["k", "k"]),
            grant("b", true, None, &["k"]),
        ],
        at_ms(0),
    );
    assert_eq!(p.len(), 1);
}

#[test]
fn no_grants_means_no_permissions() {
    assert!(resolve_effective_permissions(&[], at_ms(0)).is_empty());
}

// ---- platform-reserved-roles.test.ts ----

#[test]
fn the_generated_reserved_role_data_parses() {
    let r = RESERVED
        .as_ref()
        .expect("reserved_platform_roles.json must parse");
    assert_eq!(r.reserved_prefix, "platform_");
    assert_eq!(r.reserved_category, "platform_staff");
    assert!(!r.platform_ops_role_keys.is_empty());
}

#[test]
fn reserves_every_platform_ops_key_and_every_platform_key_used_by_a_predicate() {
    let r = RESERVED.as_ref().expect("parses");
    for key in r
        .platform_ops_role_keys
        .iter()
        .map(String::as_str)
        .chain(["platform_security_owner"])
    {
        assert!(is_reserved_platform_role_key(key), "{key}");
    }
}

#[test]
fn does_not_reserve_ordinary_tenant_keys() {
    for key in ["org_admin", "rn", "weekend_float_rn", "platformer"] {
        assert!(!is_reserved_platform_role_key(key), "{key}");
    }
}

#[test]
fn a_tenant_role_is_reserved_when_its_key_is_platform_or_its_category_is_platform_staff() {
    assert!(is_tenant_role_reserved("platform_admin", "operations"));
    assert!(is_tenant_role_reserved("helpdesk", "platform_staff"));
    assert!(!is_tenant_role_reserved("helpdesk", "operations"));
}

#[test]
fn a_tenant_owned_row_never_confers_a_reserved_key_a_platform_owned_row_does() {
    assert!(!role_confers_key(org_a(), "platform_admin", "operations"));
    assert!(role_confers_key(None, "platform_admin", "platform_staff"));
    assert!(role_confers_key(org_a(), "rn", "clinical_staff"));
}

#[test]
fn reserves_ai_safety_owner_by_exact_key_not_as_a_prefix() {
    assert!(is_reserved_platform_role_key("ai_safety_owner"));
    assert!(!is_reserved_platform_role_key("ai_safety_owner_deputy"));
    assert!(!is_reserved_platform_role_key("clinical_safety_lead"));
}

#[test]
fn a_tenant_owned_ai_safety_owner_row_confers_nothing() {
    assert!(is_tenant_role_reserved("ai_safety_owner", "clinical_staff"));
    assert!(!role_confers_key(org_a(), "ai_safety_owner", "operations"));
}

#[test]
fn a_tenant_owned_platform_staff_category_row_confers_nothing() {
    assert!(!role_confers_key(org_a(), "helpdesk", "platform_staff"));
}

// ---- superadmin (chartwarden migration 1501, ADR-0112): packages/auth `superadmin-permissions.ts` ----

fn strings(keys: &[&str]) -> Vec<String> {
    keys.iter().map(|k| (*k).to_owned()).collect()
}

#[test]
fn reserves_superadmin_by_exact_key_not_as_a_prefix() {
    assert!(is_reserved_platform_role_key("superadmin"));
    assert!(!is_reserved_platform_role_key("superadmin_deputy"));
    assert!(!is_reserved_platform_role_key("not_superadmin"));
}

#[test]
fn a_tenant_owned_superadmin_row_confers_nothing_a_platform_owned_one_does() {
    // The legacy shape: a tenant role keyed `superadmin`, older than migration 1501's CHECK. Bun drops it.
    assert!(!role_confers_key(org_a(), "superadmin", "operations"));
    assert!(!role_confers_key(org_a(), "superadmin", "admin_executive"));
    assert!(role_confers_key(None, "superadmin", "platform_staff"));
}

#[test]
fn only_the_platform_owned_superadmin_answers_from_the_catalog() {
    assert!(answers_from_catalog("superadmin", None));
    assert!(!answers_from_catalog("superadmin", org_a()));
    assert!(!answers_from_catalog("org_admin", None));
    assert!(!answers_from_catalog("platform_admin", None));
}

#[test]
fn a_platform_owned_superadmin_gets_the_whole_catalog_and_ignores_its_stored_rows() {
    let catalog = catalog_keys();
    assert!(catalog.len() > 900, "catalog has {} keys", catalog.len());
    let got = effective_permission_keys("superadmin", strings(&["audit.read"]), None);
    assert_eq!(got, catalog);
    // Same answer when it has no stored rows at all (the CLI path creates none).
    assert_eq!(
        effective_permission_keys("superadmin", Vec::new(), None),
        catalog
    );
}

#[test]
fn the_catalog_withholds_the_two_person_and_supervisory_keys_and_keeps_the_platform_ones() {
    let catalog = catalog_keys();
    for key in [
        "messaging.review",
        "messaging.urgent.send",
        "messaging.urgent.receive",
        "messaging.redact.request",
        "messaging.redact.approve",
        "encounter.closure_override",
    ] {
        assert!(!catalog.iter().any(|k| k == key), "{key} must be withheld");
    }
    // `encounter.closure_policy_admin` is deliberately NOT withheld; role.manage and patient.read are in.
    for key in [
        "encounter.closure_policy_admin",
        "role.manage",
        "patient.read",
    ] {
        assert!(catalog.iter().any(|k| k == key), "{key} must be granted");
    }
}

#[test]
fn the_catalog_is_sorted_and_has_no_duplicates() {
    let catalog = catalog_keys();
    let mut sorted = catalog.to_vec();
    sorted.sort();
    sorted.dedup();
    assert_eq!(catalog, sorted);
}

#[test]
fn the_generated_superadmin_catalog_data_parses_and_names_the_reserved_role_key() {
    let c = parse_catalog().expect("superadmin_catalog.json must parse");
    assert_eq!(c.superadmin_role_key, SUPERADMIN_ROLE_KEY);
    assert_eq!(c.permission_keys, catalog_keys());
}

#[test]
fn a_tenant_owned_superadmin_row_never_gets_the_catalog_even_past_the_confers_filter() {
    // Defence in depth (upstream `effectivePermissionKeys`): were the filter reordered or removed, ownership alone
    // keeps the catalog away from a tenant row; its stored keys pass through unchanged.
    let got = effective_permission_keys("superadmin", strings(&["patient.read"]), org_a());
    assert_eq!(got, strings(&["patient.read"]));
}

#[test]
fn an_ordinary_role_keeps_exactly_its_stored_keys() {
    for (key, org) in [
        ("org_admin", org_a()),
        ("org_admin", None),
        ("administrator", org_a()),
        ("rn", org_a()),
        ("platform_admin", None),
        ("ai_safety_owner", None),
    ] {
        assert_eq!(
            effective_permission_keys(key, strings(&["patient.read", "visit.read"]), org),
            strings(&["patient.read", "visit.read"]),
            "{key} / {org:?}"
        );
    }
    assert!(effective_permission_keys("rn", Vec::new(), org_a()).is_empty());
    assert!(role_confers_key(org_a(), "rn", "clinical_staff"));
    assert!(role_confers_key(org_a(), "org_admin", "admin_executive"));
}

// ---- Pin for superadmin_catalog.json ----
//
// The catalog is generated from upstream. This test makes every change to the file deliberate: a regenerated or
// hand-edited file fails here until someone has re-read the Rust port of `superadmin-permissions.ts` and updated the
// constants below.
//
// To update after a legitimate change:
//   bun run verify:m02-superadmin --source <upstream checkout at or after migration 1501> --write
//   cargo test -p cw-authz the_superadmin_catalog_matches_its_pin
// then copy the values from the failure message into the constants.
const CATALOG_KEY_COUNT: usize = 986;
const CATALOG_SHA256: &str = "fb58342ffa8841653d03dfa91ccc09db87645c99ff0f02e40bd7d341fffb3ae0";
const WITHHELD_KEYS: [&str; 6] = [
    "encounter.closure_override",
    "messaging.redact.approve",
    "messaging.redact.request",
    "messaging.review",
    "messaging.urgent.receive",
    "messaging.urgent.send",
];

#[test]
fn the_superadmin_catalog_matches_its_pin() {
    use sha2::{Digest, Sha256};

    let file: serde_json::Value =
        serde_json::from_str(CATALOG_JSON).expect("superadmin_catalog.json must parse");
    let strings = |field: &str| -> Vec<String> {
        serde_json::from_value(file[field].clone()).expect("string array field")
    };

    assert_eq!(
        catalog_keys().len(),
        CATALOG_KEY_COUNT,
        "catalog key count changed"
    );
    assert_eq!(
        strings("excludedKeys"),
        WITHHELD_KEYS,
        "withheld keys changed"
    );
    assert!(
        catalog_keys()
            .iter()
            .all(|k| !WITHHELD_KEYS.contains(&k.as_str())),
        "the catalog contains a withheld key"
    );
    let digest = format!("{:x}", Sha256::digest(CATALOG_JSON.as_bytes()));
    assert_eq!(
        digest, CATALOG_SHA256,
        "superadmin_catalog.json changed: update the pin (see the comment above)"
    );
}
