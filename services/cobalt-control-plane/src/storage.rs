//! Lightweight S3-compatible MinIO client with AWS Signature Version 4
//! request signing and pre-signed GET URL generation (zero external AWS SDKs).

use std::fmt::Write as _;

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

use crate::config::MinioConfig;

type HmacSha256 = Hmac<Sha256>;

/// S3-compatible object storage client targeting MinIO.
#[derive(Debug, Clone)]
pub struct MinioStore {
    cfg: MinioConfig,
    http: reqwest::Client,
}

impl MinioStore {
    pub fn new(cfg: MinioConfig, http: reqwest::Client) -> Self {
        Self { cfg, http }
    }

    pub fn bucket(&self) -> &str {
        &self.cfg.bucket
    }

    /// Ensures the configured bucket exists in MinIO (creates it if missing).
    pub async fn ensure_bucket(&self) -> Result<()> {
        let now = Utc::now();
        let path = format!("/{}", self.cfg.bucket);
        let head_headers = self.sign_headers("HEAD", &path, "", &[], now)?;
        let url = format!("{}{}", self.cfg.endpoint, path);

        let mut req = self.http.head(&url);
        for (k, v) in head_headers {
            req = req.header(k, v);
        }
        let resp = req
            .send()
            .await
            .with_context(|| format!("failed contacting MinIO at {}", self.cfg.endpoint))?;

        if resp.status().is_success() {
            return Ok(());
        }

        let put_headers = self.sign_headers("PUT", &path, "", &[], now)?;
        let mut create_req = self.http.put(&url);
        for (k, v) in put_headers {
            create_req = create_req.header(k, v);
        }
        let create_resp = create_req
            .send()
            .await
            .context("failed creating bucket in MinIO")?;
        let status = create_resp.status();
        if !status.is_success() && status != reqwest::StatusCode::CONFLICT {
            let body = create_resp.text().await.unwrap_or_default();
            bail!("MinIO create bucket failed ({status}): {body}");
        }
        Ok(())
    }

    /// Uploads an object to `<bucket>/<key>`.
    pub async fn put_object(&self, key: &str, bytes: Vec<u8>, content_type: &str) -> Result<()> {
        let now = Utc::now();
        let path = object_path(&self.cfg.bucket, key);
        let headers = self.sign_headers("PUT", &path, "", &bytes, now)?;
        let url = format!("{}{}", self.cfg.endpoint, path);

        let mut req = self.http.put(&url).header("content-type", content_type);
        for (k, v) in headers {
            req = req.header(k, v);
        }
        let resp = req
            .body(bytes)
            .send()
            .await
            .with_context(|| format!("failed uploading object {key} to MinIO"))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            bail!("MinIO PUT {key} failed ({status}): {body}");
        }
        Ok(())
    }

    /// Downloads an object from `<bucket>/<key>`.
    #[allow(dead_code)]
    pub async fn get_object(&self, key: &str) -> Result<Vec<u8>> {
        let now = Utc::now();
        let path = object_path(&self.cfg.bucket, key);
        let headers = self.sign_headers("GET", &path, "", &[], now)?;
        let url = format!("{}{}", self.cfg.endpoint, path);

        let mut req = self.http.get(&url);
        for (k, v) in headers {
            req = req.header(k, v);
        }
        let resp = req
            .send()
            .await
            .with_context(|| format!("failed downloading object {key} from MinIO"))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            bail!("MinIO GET {key} failed ({status}): {body}");
        }
        Ok(resp.bytes().await?.to_vec())
    }

    /// Generates an AWS SigV4 pre-signed GET URL valid for `expires_secs` seconds.
    pub fn presign_get_url(&self, key: &str, expires_secs: u64) -> Result<String> {
        self.presign_get_url_at(key, expires_secs, Utc::now())
    }

    pub fn presign_get_url_at(
        &self,
        key: &str,
        expires_secs: u64,
        now: DateTime<Utc>,
    ) -> Result<String> {
        let host = endpoint_host(&self.cfg.endpoint)?;
        let path = object_path(&self.cfg.bucket, key);
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();
        let scope = format!("{date_stamp}/{}/s3/aws4_request", self.cfg.region);
        let credential = format!("{}/{scope}", self.cfg.access_key);

        let mut query_params = [
            ("X-Amz-Algorithm", "AWS4-HMAC-SHA256".to_string()),
            ("X-Amz-Credential", credential),
            ("X-Amz-Date", amz_date),
            ("X-Amz-Expires", expires_secs.to_string()),
            ("X-Amz-SignedHeaders", "host".to_string()),
        ];
        query_params.sort_by(|a, b| a.0.cmp(b.0));

        let canonical_query = query_params
            .iter()
            .map(|(k, v)| format!("{}={}", uri_encode(k, true), uri_encode(v, true)))
            .collect::<Vec<_>>()
            .join("&");

        let canonical_headers = format!("host:{host}\n");
        let canonical_request =
            format!("GET\n{path}\n{canonical_query}\n{canonical_headers}\nhost\nUNSIGNED-PAYLOAD");

        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{}\n{scope}\n{}",
            now.format("%Y%m%dT%H%M%SZ"),
            sha256_hex(canonical_request.as_bytes())
        );

        let signing_key = derive_signing_key(&self.cfg.secret_key, &date_stamp, &self.cfg.region);
        let signature = hex::encode(hmac_sha256(&signing_key, string_to_sign.as_bytes()));

        Ok(format!(
            "{}{}?{}&X-Amz-Signature={}",
            self.cfg.endpoint, path, canonical_query, signature
        ))
    }

    fn sign_headers(
        &self,
        method: &str,
        canonical_uri: &str,
        canonical_query: &str,
        payload: &[u8],
        now: DateTime<Utc>,
    ) -> Result<Vec<(String, String)>> {
        let host = endpoint_host(&self.cfg.endpoint)?;
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();
        let payload_hash = sha256_hex(payload);

        let canonical_headers =
            format!("host:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n");
        let signed_headers = "host;x-amz-content-sha256;x-amz-date";

        let canonical_request = format!(
            "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
        );

        let scope = format!("{date_stamp}/{}/s3/aws4_request", self.cfg.region);
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
            sha256_hex(canonical_request.as_bytes())
        );

        let signing_key = derive_signing_key(&self.cfg.secret_key, &date_stamp, &self.cfg.region);
        let signature = hex::encode(hmac_sha256(&signing_key, string_to_sign.as_bytes()));

        let authorization = format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
            self.cfg.access_key
        );

        Ok(vec![
            ("host".to_string(), host),
            ("x-amz-date".to_string(), amz_date),
            ("x-amz-content-sha256".to_string(), payload_hash),
            ("authorization".to_string(), authorization),
        ])
    }
}

fn object_path(bucket: &str, key: &str) -> String {
    let encoded_key = uri_encode(key.trim_start_matches('/'), false);
    format!("/{bucket}/{encoded_key}")
}

fn endpoint_host(endpoint: &str) -> Result<String> {
    let parsed = reqwest::Url::parse(endpoint)
        .with_context(|| format!("invalid MINIO_ENDPOINT URL `{endpoint}`"))?;
    let host = parsed.host_str().context("MINIO_ENDPOINT missing host")?;
    Ok(match parsed.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    })
}

fn derive_signing_key(secret: &str, date_stamp: &str, region: &str) -> Vec<u8> {
    let k_date = hmac_sha256(format!("AWS4{secret}").as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    hmac_sha256(&k_service, b"aws4_request")
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn uri_encode(input: &str, encode_slash: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'_' | b'.' | b'~')
            || (!encode_slash && byte == b'/')
        {
            out.push(byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn presigned_url_contains_valid_sigv4_query_params() {
        let store = MinioStore::new(
            MinioConfig {
                endpoint: "http://127.0.0.1:9000".into(),
                region: "us-east-1".into(),
                bucket: "cobalt-bundles".into(),
                access_key: "cobalt".into(),
                secret_key: "cobaltminio".into(),
            },
            reqwest::Client::new(),
        );

        let fixed = Utc.with_ymd_and_hms(2026, 12, 12, 11, 0, 0).unwrap();
        let url = store
            .presign_get_url_at("candidate/demo/0.1.0/bundle.tar.gz", 900, fixed)
            .unwrap();

        assert!(url.starts_with(
            "http://127.0.0.1:9000/cobalt-bundles/candidate/demo/0.1.0/bundle.tar.gz?"
        ));
        assert!(url.contains("X-Amz-Algorithm=AWS4-HMAC-SHA256"));
        assert!(url.contains("X-Amz-Credential=cobalt%2F20261212%2Fus-east-1%2Fs3%2Faws4_request"));
        assert!(url.contains("X-Amz-Date=20261212T110000Z"));
        assert!(url.contains("X-Amz-Expires=900"));
        assert!(url.contains("X-Amz-SignedHeaders=host"));
        assert!(url.contains("&X-Amz-Signature="));
    }
}
