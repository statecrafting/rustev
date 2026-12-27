//! Spec 031 3.6.2 and 3.10: what the changelog states about superseded
//! versions, a first release and amendment edges.
use rustev_release::changelog::{Inputs, PlanIdentity, Spec, render};

fn inputs() -> Inputs {
    Inputs {
        version: "0.2.0".into(),
        previous: Some("v0.1.0".into()),
        commit: "abc".into(),
        msrv: "1.88".into(),
        edition: "2024".into(),
        ..Inputs::default()
    }
}

#[test]
fn a_superseded_version_is_listed_until_its_end_date() {
    let mut i = inputs();
    let none = "- Superseded document and protocol versions: none.\n";
    assert!(render(&i).contains(none));
    i.superseded = vec![
        ("synthetic.b/1".into(), "2027-02-02".into()),
        ("synthetic.a/1".into(), "2027-01-01".into()),
    ];
    let text = render(&i);
    assert!(!text.contains(none), "{text}");
    assert!(
        text.contains(
            "- `synthetic.a/1` is superseded; it stays readable until 2027-01-01.\n\
             - `synthetic.b/1` is superseded; it stays readable until 2027-02-02.\n"
        ),
        "{text}"
    );
}

#[test]
fn a_first_release_compares_no_plan_identity() {
    let mut i = inputs();
    i.plan_ids = vec![PlanIdentity {
        plan: "support".into(),
        before: None,
        after: "sha256:1".into(),
    }];
    let compared = "no reference plan's `PlanId` changed";
    assert!(render(&i).contains(compared));
    i.previous = None;
    let text = render(&i);
    assert!(!text.contains(compared), "{text}");
    assert!(
        text.contains(
            "first release, nothing to compare. Reference plans:\n  - `support`: `sha256:1`\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("at commit `abc`, the first release"),
        "{text}"
    );
}

#[test]
fn a_listed_spec_names_the_specs_it_amends() {
    let mut i = inputs();
    let spec = |id: &str, amends: &[&str]| Spec {
        id: id.into(),
        title: "synthetic".into(),
        status: "approved".into(),
        implementation: "pending".into(),
        amends: amends.iter().map(|s| s.to_string()).collect(),
        section_digests: Default::default(),
    };
    i.after = vec![spec("003-c", &["002-b", "001-a"]), spec("004-d", &[])];
    let text = render(&i);
    assert_eq!(text.matches("- Amends:").count(), 1, "{text}");
    assert!(text.contains("- Amends: 001-a, 002-b.\n"), "{text}");
}
