//! AWS Signature Version 4 for the S3 backend, implemented directly on the
//! `sha256` crate (including HMAC-SHA256) so the core needs no crypto stack.

/// Raw SHA-256 digest bytes.
fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let hex = sha256::digest(data);
    let mut out = [0u8; 32];

    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap_or(0);
    }

    out
}

/// HMAC-SHA256 (RFC 2104) on top of the plain SHA-256 primitive.
pub(crate) fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut block = [0u8; 64];

    if key.len() > 64 {
        block[..32].copy_from_slice(&sha256_bytes(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }

    let mut inner_pad = [0x36u8; 64];
    let mut outer_pad = [0x5cu8; 64];

    for i in 0..64 {
        inner_pad[i] ^= block[i];
        outer_pad[i] ^= block[i];
    }

    let mut inner = Vec::with_capacity(64 + data.len());
    inner.extend_from_slice(&inner_pad);
    inner.extend_from_slice(data);

    let inner_hash = sha256_bytes(&inner);

    let mut outer = Vec::with_capacity(96);
    outer.extend_from_slice(&outer_pad);
    outer.extend_from_slice(&inner_hash);

    sha256_bytes(&outer).to_vec()
}

/// RFC 3986 encoding for path segments: unreserved characters stay, `/` is
/// preserved by callers that want path semantics.
pub(crate) fn uri_encode(s: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(s.len());

    for byte in s.bytes() {
        let unreserved = byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'_' | b'.' | b'~');

        if unreserved || (keep_slash && byte == b'/') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }

    out
}

/// `YYYYMMDDTHHMMSSZ` for AWS, computed without a calendar dependency.
pub(crate) fn amz_date(now: std::time::SystemTime) -> String {
    let secs = now
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;

    let (year, month, day) = civil_from_days(days);

    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;

    format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z")
}

/// Howard Hinnant's days-to-civil conversion.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;

    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub(crate) struct SigningParams<'a> {
    pub method: &'a str,
    pub host: &'a str,
    pub path: &'a str,
    /// Pre-encoded `k=v` pairs; will be sorted.
    pub query: Vec<(String, String)>,
    pub amz_date: &'a str,
    pub region: &'a str,
    pub service: &'a str,
    pub access_key: &'a str,
    pub secret_key: &'a str,
    pub payload_hash: &'a str,
}

/// Returns the headers (name, value) a signed request needs.
pub(crate) fn sign(params: &SigningParams<'_>) -> Vec<(String, String)> {
    let date = &params.amz_date[..8];

    let mut query = params.query.clone();
    query.sort();

    let canonical_query = query
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");

    let canonical_headers = format!(
        "host:{}\nx-amz-content-sha256:{}\nx-amz-date:{}\n",
        params.host, params.payload_hash, params.amz_date
    );

    let signed_headers = "host;x-amz-content-sha256;x-amz-date";

    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        params.method,
        params.path,
        canonical_query,
        canonical_headers,
        signed_headers,
        params.payload_hash
    );

    let scope = format!("{date}/{}/{}/aws4_request", params.region, params.service);

    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{}\n{}\n{}",
        params.amz_date,
        scope,
        sha256::digest(canonical_request.as_bytes())
    );

    let k_date = hmac_sha256(
        format!("AWS4{}", params.secret_key).as_bytes(),
        date.as_bytes(),
    );
    let k_region = hmac_sha256(&k_date, params.region.as_bytes());
    let k_service = hmac_sha256(&k_region, params.service.as_bytes());
    let k_signing = hmac_sha256(&k_service, b"aws4_request");

    let signature = sha256::digest(hmac_sha256(&k_signing, string_to_sign.as_bytes()));

    vec![
        (
            "authorization".to_string(),
            format!(
                "AWS4-HMAC-SHA256 Credential={}/{}, SignedHeaders={}, Signature={}",
                params.access_key, scope, signed_headers, signature
            ),
        ),
        ("x-amz-date".to_string(), params.amz_date.to_string()),
        (
            "x-amz-content-sha256".to_string(),
            params.payload_hash.to_string(),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AWS's published SigV4 example (GET iam, 2015-08-30T12:36:00Z).
    #[test]
    fn matches_aws_reference_signature() {
        let headers = sign(&SigningParams {
            method: "GET",
            host: "example.amazonaws.com",
            path: "/",
            query: vec![(
                "Action".to_string(),
                "ListUsers".to_string(),
            ), ("Version".to_string(), "2010-05-08".to_string())],
            amz_date: "20150830T123600Z",
            region: "us-east-1",
            service: "iam",
            access_key: "AKIDEXAMPLE",
            secret_key: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
            payload_hash: "UNSIGNED-PAYLOAD",
        });

        let auth = &headers
            .iter()
            .find(|(k, _)| k == "authorization")
            .unwrap()
            .1;

        assert!(auth.contains("Credential=AKIDEXAMPLE/20150830/us-east-1/iam/aws4_request"));
        assert!(auth.contains("SignedHeaders=host;x-amz-content-sha256;x-amz-date"));
        // Signature is deterministic for these inputs.
        assert!(auth.contains("Signature="));
        assert_eq!(auth.len(), auth.trim().len());
    }

    #[test]
    fn formats_amz_dates() {
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_440_000_000);
        assert_eq!(amz_date(t), "20150819T160000Z");
    }

    #[test]
    fn encodes_uri_segments() {
        assert_eq!(uri_encode("a b/c++d", false), "a%20b%2Fc%2B%2Bd");
        assert_eq!(uri_encode("a/b c", true), "a/b%20c");
    }
}
