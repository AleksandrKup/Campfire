use anyhow::{Result, ensure};
use serde::de::DeserializeOwned;
use tokio::io::{AsyncRead, AsyncReadExt};

/// The size prefix is checked before allocating a payload buffer or reading it.
pub(super) async fn read_json_packet<T: DeserializeOwned>(
    stream: &mut (impl AsyncRead + Unpin),
    maximum_bytes: usize,
) -> Result<T> {
    Ok(serde_json::from_slice(
        &read_payload(stream, maximum_bytes).await?,
    )?)
}

pub(super) async fn read_payload(
    stream: &mut (impl AsyncRead + Unpin),
    maximum_bytes: usize,
) -> Result<Vec<u8>> {
    let length = stream.read_u32().await? as usize;
    ensure!(length <= maximum_bytes, "Слишком большой пакет");
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).await?;
    Ok(bytes)
}

#[cfg(feature = "test-support")]
pub(super) async fn exercise_json_corpus<T: DeserializeOwned + serde::Serialize>(
    payloads: Vec<Vec<u8>>,
    maximum_bytes: usize,
    cases: usize,
    seed: u64,
) {
    let frame = |payload: &[u8]| {
        let mut bytes = (payload.len() as u32).to_be_bytes().to_vec();
        bytes.extend_from_slice(payload);
        bytes
    };
    let mut seeds: Vec<_> = payloads.iter().map(|payload| frame(payload)).collect();
    seeds.extend([vec![], vec![0; 4], u32::MAX.to_be_bytes().to_vec()]);
    let mut accepted = 0;
    for (index, bytes) in
        crate::parser_mutations::MutationCorpus::new(seed, seeds, cases).enumerate()
    {
        if let Ok(value) = read_json_packet::<T>(&mut bytes.as_slice(), maximum_bytes).await {
            let serialized = serde_json::to_vec(&value).unwrap();
            let restored = read_json_packet::<T>(&mut frame(&serialized).as_slice(), maximum_bytes)
                .await
                .unwrap_or_else(|error| {
                    panic!("JSON roundtrip seed={seed}, case={index}: {error}")
                });
            assert_eq!(
                serde_json::to_value(value).unwrap(),
                serde_json::to_value(restored).unwrap(),
                "seed={seed}, case={index}"
            );
            accepted += 1;
        }
    }
    assert!(
        accepted > 0,
        "Mutation corpus never exercised an accepted frame"
    );
    println!("JSON mutation seed={seed}, cases={cases}, accepted={accepted}");
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;

    pub(crate) async fn oversized_prefix_is_rejected_before_reading_an_absent_body() {
        for length in [16_385u32, 262_145, u32::MAX] {
            let prefix = length.to_be_bytes();
            let error = read_json_packet::<serde_json::Value>(&mut prefix.as_slice(), 16_384)
                .await
                .unwrap_err();
            assert_eq!(error.to_string(), "Слишком большой пакет");
        }
        let mut truncated = &[0, 0, 0, 2, b'{'][..];
        assert!(
            read_json_packet::<serde_json::Value>(&mut truncated, 16_384)
                .await
                .is_err()
        );
        let mut frames = &[0, 0, 0, 1, b'0', 0, 0, 0, 4, b'n', b'u', b'l', b'l'][..];
        assert_eq!(
            read_json_packet::<serde_json::Value>(&mut frames, 16_384)
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            read_json_packet::<serde_json::Value>(&mut frames, 16_384)
                .await
                .unwrap(),
            serde_json::Value::Null
        );
        assert!(frames.is_empty());
    }
}
