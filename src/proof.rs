//! Verify the requested path in a signed repository snapshot. A partial CAR
//! contains neither the other records nor a proof that this is the latest head.
use anyhow::{Context, Result, ensure};
use atproto_identity::key::{self, KeyType};
use atproto_record::tid::Tid;
use atproto_repo::{MemoryRepository, RecordPath, RepoConfig};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::discovery::Location;

#[derive(Debug, Serialize, Deserialize)]
pub struct Proof {
    pub commit: String,
    pub rev: String,
    pub key: String,
    #[serde(skip)]
    pub car: Vec<u8>,
}

pub fn signing_key<'a>(doc: &'a Value, did: &str) -> Result<&'a str> {
    let id = format!("{did}#atproto");
    doc["verificationMethod"]
        .as_array()
        .context("missing verification methods")?
        .iter()
        .find(|v| {
            (v["id"] == "#atproto" || v["id"] == id)
                && v["controller"] == did
                && v["type"] == "Multikey"
        })
        .and_then(|v| v["publicKeyMultibase"].as_str())
        .context("missing repository signing key")
}

pub async fn verify(
    location: &Location,
    multibase: &str,
    car: Vec<u8>,
) -> Result<(Proof, Option<Value>)> {
    ensure!(
        multibase.starts_with('z') && multibase.len() <= 128,
        "invalid repository Multikey"
    );
    let public = key::identify_key(multibase)?;
    ensure!(
        matches!(public.key_type(), KeyType::P256Public | KeyType::K256Public)
            && public.bytes().len() == 33,
        "expected a compressed repository public key"
    );

    // from_car_verified walks the entire tree, which requires a full export.
    // Keep the CAR loader's CID checks and verify the commit explicitly
    // before traversing just the signed path available in sync.getRecord.
    let mut config = RepoConfig::default().with_verify_signatures(false);
    config.limits.max_block_count = 256;
    config.limits.max_memory_bytes = 2 * 1024 * 1024;
    let repo = MemoryRepository::from_car(car.as_slice(), config).await?;
    let commit = repo.commit();
    ensure!(commit.did == location.did, "unexpected repository DID");
    Tid::decode(&commit.rev)?;
    key::validate(&public, &commit.sig, &commit.signing_bytes()?)
        .context("invalid repository signature")?;

    let path = RecordPath::new(&location.collection, &location.rkey);
    let record = if let Some(value) = repo.get_record(&path).await? {
        let cid = repo
            .get_record_cid(&path)
            .await?
            .context("missing record CID")?;
        Some(json!({"uri":location.uri(),"cid":cid.to_string(),"value":value}))
    } else {
        None
    };
    let proof = Proof {
        commit: commit.cid()?.to_string(),
        rev: commit.rev.clone(),
        key: multibase.into(),
        car,
    };
    Ok((proof, record))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use atproto_repo::{CarWriter, Commit, Mst, compute_cid};

    pub async fn fixture(location: &Location, key_type: KeyType) -> Result<(Value, Vec<u8>)> {
        let secret = key::generate_key(key_type)?;
        let key = key::to_public(&secret)?.to_string();
        let doc = json!({"id":location.did,"verificationMethod":[{
            "id":"#atproto","type":"Multikey","controller":location.did,"publicKeyMultibase":key.strip_prefix("did:key:").unwrap()
        }],"service":[{"id":"#atproto_pds","type":"AtprotoPersonalDataServer","serviceEndpoint":"https://pds.example.org"}]});
        let path = format!("{}/{}", location.collection, location.rkey);
        let record = atproto_dasl::to_vec_from_json(
            &json!({"$type":location.collection,"name":"foo","createdAt":"2026-01-01T00:00:00Z"}),
        )?;
        let mut tree = Mst::new_in_memory();
        let root = tree.insert(&path, compute_cid(&record)).await?;
        let unsigned =
            Commit::new_unsigned(location.did.clone(), root, "3jui7kd2z2y2e".into(), None);
        let sig = key::sign(&secret, &unsigned.to_bytes()?)?;
        let commit = unsigned.sign(sig);
        let mut writer = CarWriter::new(Vec::new(), vec![commit.cid()?]).await?;
        writer.write_data(&commit.to_bytes()?).await?;
        for bytes in tree.covering_proof(&path).await?.values() {
            writer.write_data(bytes).await?;
        }
        writer.write_data(&record).await?;
        Ok((doc, writer.finish().await?))
    }

    #[tokio::test]
    async fn signed_membership_and_absence_require_the_correct_repository() -> Result<()> {
        for kind in [KeyType::P256Private, KeyType::K256Private] {
            let mut loc = Location {
                did: "did:web:example.org".into(),
                collection: "cafe.conrad.pkg.package".into(),
                rkey: "foo".into(),
            };
            let (doc, mut car) = fixture(&loc, kind).await?;
            let key = signing_key(&doc, &loc.did)?;
            let (_, record) = verify(&loc, key, car.clone()).await?;
            assert_eq!(record.unwrap()["uri"], loc.uri());
            let (other, _) = fixture(&loc, KeyType::P256Private).await?;
            assert!(
                verify(&loc, signing_key(&other, &loc.did)?, car.clone())
                    .await
                    .is_err()
            );
            loc.rkey = "absent".into();
            assert!(verify(&loc, key, car.clone()).await?.1.is_none());
            loc.did = "did:web:other.org".into();
            assert!(verify(&loc, key, car.clone()).await.is_err());
            loc.did = "did:web:example.org".into();
            loc.rkey = "foo".into();
            *car.last_mut().unwrap() ^= 1;
            assert!(verify(&loc, key, car).await.is_err());
        }
        Ok(())
    }

    #[tokio::test]
    async fn incomplete_proofs_are_not_absence() -> Result<()> {
        let loc = Location {
            did: "did:web:example.org".into(),
            collection: "cafe.conrad.pkg.package".into(),
            rkey: "foo".into(),
        };
        let (doc, car) = fixture(&loc, KeyType::P256Private).await?;
        let key = signing_key(&doc, &loc.did)?;
        let mut reader = atproto_repo::CarReader::new(car.as_slice()).await?;
        // The fixture puts the commit first, then the tree, then the record.
        for _ in 0..2 {
            reader.next_block().await?.unwrap();
            let prefix = car[..reader.bytes_read() as usize].to_vec();
            assert!(verify(&loc, key, prefix).await.is_err());
        }
        Ok(())
    }
}
