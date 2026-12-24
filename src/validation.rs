//! Only local schemas participate in validation. Publisher data cannot
//! select a remote schema or change the meaning of a strong reference.
use std::sync::LazyLock;

use anyhow::{Result, bail, ensure};
use atproto_lexicon::validation::{BaseCatalog, SchemaDef, ValidateFlags, validate_record};
use atproto_record::tid::Tid;
use serde_json::Value;

use crate::discovery::Location;

static CATALOG: LazyLock<BaseCatalog> = LazyLock::new(|| {
    let mut catalog = BaseCatalog::new();
    for schema in [
        include_str!("../lexicons/cafe.conrad.pkg.package.json"),
        include_str!("../lexicons/cafe.conrad.pkg.release.json"),
        include_str!("../lexicons/cafe.conrad.pkg.build.json"),
        include_str!("../lexicons/cafe.conrad.pkg.criterion.json"),
        include_str!("../lexicons/cafe.conrad.pkg.audit.json"),
        include_str!("../lexicons/cafe.conrad.pkg.trust.json"),
        include_str!("../lexicons/cafe.conrad.pkg.defs.json"),
        include_str!("../lexicons/cafe.conrad.pkg.vetDefs.json"),
        r#"{"lexicon":1,"id":"com.atproto.repo.strongRef","defs":{"main":{
            "type":"object","required":["uri","cid"],"properties":{
                "uri":{"type":"string","format":"at-uri"},
                "cid":{"type":"string","format":"cid"}
            }}}}"#,
    ] {
        catalog
            .add_schema_json(schema)
            .expect("invalid embedded Lexicon");
    }
    catalog
});

pub fn check(location: &Location, value: &Value) -> Result<()> {
    let nsid = &location.collection;
    let Some(SchemaDef::Record(schema)) = CATALOG.get_schema(nsid).and_then(|file| file.main())
    else {
        bail!("unknown record collection");
    };
    match schema.key.as_deref() {
        Some("tid") => {
            Tid::decode(&location.rkey)?;
        }
        Some("any") => {}
        _ => bail!("unsupported record key"),
    }
    ensure!(value["$type"] == *nsid, "unexpected record type");
    validate_record(nsid, value, &*CATALOG, ValidateFlags::empty())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn location(name: &str) -> Location {
        Location {
            did: "did:web:example.org".into(),
            collection: format!("cafe.conrad.pkg.{name}"),
            rkey: "3jui7kd2z2y2e".into(),
        }
    }

    #[test]
    fn all_collections_resolve_local_and_external_references() -> Result<()> {
        let uri = "at://did:web:example.org/cafe.conrad.pkg.package/foo";
        let reference =
            json!({"uri":uri,"cid":"bafyreid2ytrm2zy5k7fyeau2wzjqjzne7d6ibm5yodvkl2e5gro24mpshe"});
        for (name, mut value) in [
            ("package", json!({"name":"foo"})),
            (
                "release",
                json!({"package":uri,"version":"1","source":{"url":"https://example.org","integrity":{"algorithm":"sha256","digest":"abc"}}}),
            ),
            (
                "build",
                json!({"release":reference,"root":".","buildSystem":"cargo"}),
            ),
            (
                "criterion",
                json!({"name":"test","description":"description"}),
            ),
            (
                "audit",
                json!({"subject":{"$type":"cafe.conrad.pkg.audit#full","package":{"purl":"pkg:cargo/foo@1"}},"criteria":[reference]}),
            ),
            (
                "trust",
                json!({"subject":"did:web:example.org","criteria":[reference]}),
            ),
        ] {
            let loc = location(name);
            value["$type"] = json!(loc.collection);
            value["createdAt"] = json!("2026-01-01T00:00:00Z");
            check(&loc, &value)?;
            value["createdAt"] = json!("bad");
            assert!(check(&loc, &value).is_err());
        }
        Ok(())
    }

    #[test]
    fn rejects_invalid_fields_and_record_keys() {
        let mut loc = location("trust");
        let mut value = json!({"$type":loc.collection,"createdAt":"2026-01-01T00:00:00Z","subject":"did:web:example.org","criteria":[{"uri":"bad"}]});
        assert!(check(&loc, &value).is_err());
        value["criteria"] = json!([]);
        assert!(check(&loc, &value).is_ok());
        loc.rkey = "foo".into();
        assert!(check(&loc, &value).is_err());
        let loc = location("package");
        let mut value = json!({"$type":loc.collection,"createdAt":"2026-01-01T00:00:00Z"});
        assert!(check(&loc, &value).is_err());
        value["name"] = json!("é".repeat(65));
        assert!(check(&loc, &value).is_err());
    }

    #[test]
    fn explicit_audits_require_immutable_subjects() -> Result<()> {
        let audit = location("audit");
        let mut record =
            json!({"$type":audit.collection,"createdAt":"2026-01-01T00:00:00Z","criteria":[]});
        for name in ["library", "build", "buildViolation"] {
            let mut subject = json!({"$type":format!("cafe.conrad.pkg.audit#{name}")});
            record["subject"] = subject.clone();
            assert!(check(&audit, &record).is_err());
            if name == "library" {
                subject["purl"] = json!("pkg:cargo/example@1.2.3");
                subject["integrity"] = json!({"algorithm":"sha256","digest":"a".repeat(64)});
            } else {
                subject["build"] = json!({"uri":location("build").uri(),"cid":"bafyreid2ytrm2zy5k7fyeau2wzjqjzne7d6ibm5yodvkl2e5gro24mpshe"});
            }
            record["subject"] = subject;
            check(&audit, &record)?;
        }
        Ok(())
    }
}
