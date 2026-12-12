use super::*;

fn renewal(destinations: Vec<MtlsDestination>, audiences: &[&str]) -> IdentityGrant {
    let mut renewed = grant(destinations, audiences);
    renewed.scheduling_lease = SchedulingLease::new(
        b"renewed".to_vec(),
        SystemTime::now() + Duration::from_secs(900),
    );
    renewed
}

fn lease_expiry(credentials: &WorkloadCredentials) -> SystemTime {
    credentials.entry("w1").unwrap().lease_expires_at()
}

#[tokio::test]
async fn a_renewal_that_adds_an_audience_starts_keeping_its_svid() {
    let issuer = FakeIssuer::new(Duration::from_secs(600));
    let credentials = store(issuer.clone());
    credentials.bind("w1", grant(vec![], &["sts"])).unwrap();
    credentials.admit("w1", &app()).unwrap();
    eventually(|| {
        credentials
            .jwt_source("w1", "sts")
            .unwrap()
            .current()
            .is_ok()
    })
    .await;
    assert!(credentials.jwt_source("w1", "vault").is_none());

    let renewed = renewal(vec![], &["sts", "vault"]);
    let expires = renewed.scheduling_lease.expires_at();
    credentials.renew_grant("w1", renewed).unwrap();
    assert_eq!(lease_expiry(&credentials), expires);
    let vault = credentials.jwt_source("w1", "vault").unwrap();
    eventually(|| vault.current().is_ok()).await;
    assert!(
        credentials
            .jwt_source("w1", "sts")
            .unwrap()
            .current()
            .is_ok()
    );
    assert_eq!(issuer.jwt_calls.load(Ordering::SeqCst), 2);

    credentials.release("w1");
    assert!(vault.current().is_err(), "an added audience is revoked too");
}

#[tokio::test]
async fn a_renewal_before_admit_is_kept_for_admit() {
    let issuer = FakeIssuer::new(Duration::from_secs(600));
    let credentials = store(issuer.clone());
    credentials.bind("w1", grant(vec![], &["sts"])).unwrap();
    credentials
        .renew_grant("w1", renewal(vec![], &["sts", "vault"]))
        .unwrap();
    credentials.admit("w1", &app()).unwrap();
    let vault = credentials.jwt_source("w1", "vault").unwrap();
    eventually(|| vault.current().is_ok()).await;
    credentials.release_all();
}

#[tokio::test]
async fn a_renewal_that_adds_a_destination_starts_presenting_the_x509_svid() {
    let issuer = FakeIssuer::new(Duration::from_secs(600));
    let credentials = store(issuer.clone());
    credentials.bind("w1", grant(vec![], &["sts"])).unwrap();
    credentials.admit("w1", &app()).unwrap();
    eventually(|| {
        credentials
            .jwt_source("w1", "sts")
            .unwrap()
            .current()
            .is_ok()
    })
    .await;
    assert_eq!(issuer.x509_calls.load(Ordering::SeqCst), 0);
    assert!(!credentials.grants_mtls_destination("w1", "127.0.0.1", 8443));

    let destination = MtlsDestination::new("127.0.0.1", 8443).unwrap();
    credentials
        .renew_grant("w1", renewal(vec![destination], &["sts"]))
        .unwrap();
    assert!(credentials.grants_mtls_destination("w1", "127.0.0.1", 8443));
    eventually(|| credentials.spiffe_id("w1").is_some()).await;

    let another = MtlsDestination::new("127.0.0.1", 9443).unwrap();
    let both = vec![MtlsDestination::new("127.0.0.1", 8443).unwrap(), another];
    credentials
        .renew_grant("w1", renewal(both, &["sts"]))
        .unwrap();
    assert!(credentials.grants_mtls_destination("w1", "127.0.0.1", 9443));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        issuer.x509_calls.load(Ordering::SeqCst),
        1,
        "the X.509-SVID already renewing is not asked for twice"
    );
    credentials.release_all();
}

#[tokio::test]
async fn a_narrowed_renewal_is_refused_and_changes_nothing() {
    let issuer = FakeIssuer::new(Duration::from_secs(600));
    let credentials = store(issuer.clone());
    let destination = || MtlsDestination::new("127.0.0.1", 8443).unwrap();
    credentials
        .bind(
            "w1",
            grant(vec![destination()], &["sts"]).with_ingress_hosts(vec!["svc.test".into()]),
        )
        .unwrap();
    credentials.admit("w1", &app()).unwrap();
    eventually(|| credentials.spiffe_id("w1").is_some()).await;
    let before = lease_expiry(&credentials);

    let pinned = destination()
        .with_server(crate::host::trust_bundle::SpiffePeer::parse("spiffe://peer.test").unwrap());
    let ingress = |g: IdentityGrant| g.with_ingress_hosts(vec!["svc.test".into()]);
    let mut wrong_identity = ingress(renewal(vec![destination()], &["sts"]));
    wrong_identity.identity_ref = Some("other".into());
    let mut unapproved = ingress(renewal(vec![destination()], &["sts"]));
    unapproved.approved_digests = vec![digest(2)];
    for (why, narrowed) in [
        (
            "drops an audience",
            ingress(renewal(vec![destination()], &[])),
        ),
        ("drops a destination", ingress(renewal(vec![], &["sts"]))),
        (
            "pins a destination's server",
            ingress(renewal(vec![pinned], &["sts"])),
        ),
        (
            "drops an ingress host",
            renewal(vec![destination()], &["sts"]),
        ),
        ("names another identity", wrong_identity),
        ("no longer approves the loaded component", unapproved),
    ] {
        assert!(credentials.renew_grant("w1", narrowed).is_err(), "{why}");
        assert_eq!(lease_expiry(&credentials), before, "{why}");
    }
    assert!(credentials.grants_mtls_destination("w1", "127.0.0.1", 8443));
    assert!(credentials.jwt_source("w1", "sts").is_some());
    assert!(credentials.ingress_svid("svc.test").is_some());

    let mut earlier = ingress(renewal(vec![destination()], &["sts"]));
    earlier.scheduling_lease = SchedulingLease::new(
        b"earlier".to_vec(),
        SystemTime::now() + Duration::from_secs(60),
    );
    assert!(
        credentials.renew_grant("w1", earlier).is_err(),
        "a lease cannot move backward"
    );
    credentials.release_all();
}

#[tokio::test]
async fn an_added_ingress_host_is_presented_unless_another_identity_holds_it() {
    let issuer = FakeIssuer::new(Duration::from_secs(600));
    let credentials = store(issuer.clone());
    credentials
        .bind(
            "other",
            grant(vec![], &[])
                .with_identity_ref("other".into())
                .with_ingress_hosts(vec!["taken.test".into()]),
        )
        .unwrap();
    credentials
        .bind("w1", grant(vec![], &[]).with_identity_ref("i1".into()))
        .unwrap();
    credentials.admit("w1", &app()).unwrap();

    let named = |hosts: &[&str]| {
        renewal(vec![], &[])
            .with_identity_ref("i1".into())
            .with_ingress_hosts(hosts.iter().map(|h| h.to_string()).collect())
    };
    assert!(
        credentials
            .renew_grant("w1", named(&["taken.test"]))
            .is_err()
    );
    credentials
        .renew_grant("w1", named(&["SVC.test."]))
        .unwrap();
    eventually(|| credentials.ingress_svid("svc.test").is_some()).await;
    assert!(credentials.ingress_svid("taken.test").is_none());
    credentials.release_all();
}
