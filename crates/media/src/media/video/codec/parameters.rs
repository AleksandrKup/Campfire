use super::*;

/// Validated in-band parameters. A packet may repeat only part of the active set;
/// changing it requires a complete random-access point before a native decoder sees it.
#[derive(Default)]
pub(super) struct PacketParameters {
    units: Vec<[u8; 32]>,
    complete: bool,
}

impl PacketParameters {
    pub(super) fn inspect(packet: &EncodedVideoPacket) -> Result<Self> {
        use moq_mux::codec::annexb::NalIterator;

        let mut result = Self::default();
        let mut has_vps = packet.codec == VideoCodec::H264;
        let mut has_sps = false;
        let mut has_pps = false;
        let mut payload = packet.payload.clone();
        let mut units = NalIterator::new(&mut payload);
        let mut inspect = |unit: Bytes| -> Result<()> {
            let header = *unit.first().context("Пустой видеоблок")?;
            ensure!(header & 0x80 == 0, "Неверный заголовок видеоблока");
            let kind = match packet.codec {
                VideoCodec::H264 => header & 31,
                VideoCodec::H265 => {
                    ensure!(
                        unit.get(1).is_some_and(|byte| byte & 7 != 0),
                        "Неверный заголовок HEVC"
                    );
                    ensure!(
                        header & 1 == 0 && unit[1] >> 3 == 0,
                        "Многослойный HEVC не поддерживается"
                    );
                    (header >> 1) & 63
                }
            };
            let (is_vps, is_sps, is_pps) = match packet.codec {
                VideoCodec::H264 => (false, kind == 7, kind == 8),
                VideoCodec::H265 => (kind == 32, kind == 33, kind == 34),
            };
            if !(is_vps || is_sps || is_pps) {
                return Ok(());
            }
            // Parameter units have a 16-bit length in avcC/hvcC. Bounding their
            // count also prevents a hostile access unit from creating a huge cache.
            ensure!(
                unit.len() <= u16::MAX as usize && result.units.len() < 288,
                "Слишком много параметров видеопотока"
            );
            if is_sps {
                validate_coded_surface(packet, &unit)?;
                // Validate EVERY SPS, not just the first one selected by config().
                let mut annexb = Vec::with_capacity(unit.len() + 3);
                annexb.extend_from_slice(&[0, 0, 1]);
                annexb.extend_from_slice(&unit);
                let catalog = match packet.codec {
                    VideoCodec::H264 => moq_mux::codec::h264::config(&annexb)?,
                    VideoCodec::H265 => moq_mux::codec::h265::config(&annexb)?,
                };
                let width = catalog.coded_width.context("В SPS нет ширины")?;
                let height = catalog.coded_height.context("В SPS нет высоты")?;
                validate_dimensions(width, height)?;
                ensure!(
                    (width, height) == (packet.width, packet.height),
                    "Разрешение SPS не совпало с заголовком"
                );
            }
            has_vps |= is_vps;
            has_sps |= is_sps;
            has_pps |= is_pps;
            result.units.push(Sha256::digest(&unit).into());
            Ok(())
        };
        for unit in units.by_ref() {
            inspect(unit?)?;
        }
        if let Some(unit) = units.flush()? {
            inspect(unit)?;
        }
        result.complete = has_vps && has_sps && has_pps;
        Ok(result)
    }

    pub(super) fn changes(&self, active: &Self) -> bool {
        self.units.iter().any(|unit| !active.units.contains(unit))
    }

    pub(super) fn require_complete(&self) -> Result<()> {
        ensure!(
            self.complete,
            "Нет полного набора параметров ключевого кадра"
        );
        Ok(())
    }
}

/// The catalog reports the visible (cropped) size. Limit the actual coded
/// surface too, allowing only codec block padding instead of arbitrary cropping.
pub(super) fn validate_coded_surface(packet: &EncodedVideoPacket, unit: &[u8]) -> Result<()> {
    let (width, height) = match packet.codec {
        VideoCodec::H264 => h264_coded_size(unit)?,
        VideoCodec::H265 => hevc_coded_size(unit)?,
    };
    ensure!(
        width > 0
            && height > 0
            && width <= u64::from(packet.width.div_ceil(64)) * 64
            && height <= u64::from(packet.height.div_ceil(64)) * 64,
        "Кодируемая поверхность больше заявленного изображения"
    );
    Ok(())
}

pub(super) fn hevc_coded_size(unit: &[u8]) -> Result<(u64, u64)> {
    use h264_parser::{bitreader::BitReader, eg::read_ue};
    ensure!(unit.len() >= 3, "Короткий SPS HEVC");
    let raw = h264_parser::nal::ebsp_to_rbsp(&unit[2..]);
    let mut bits = BitReader::new(&raw);
    bits.skip_bits(4)?; // sps_video_parameter_set_id
    let sublayers = bits.read_bits(3)?;
    ensure!(sublayers <= 6, "Слишком много подслоёв HEVC");
    bits.skip_bits(1)?; // sps_temporal_id_nesting_flag
    bits.skip_bits(96)?; // general profile_tier_level including level_idc
    let mut present = [(false, false); 6];
    for flags in &mut present[..sublayers as usize] {
        *flags = (bits.read_flag()?, bits.read_flag()?);
    }
    if sublayers > 0 {
        bits.skip_bits((8 - sublayers) * 2)?;
    }
    for (profile, level) in &present[..sublayers as usize] {
        bits.skip_bits(u32::from(*profile) * 88 + u32::from(*level) * 8)?;
    }
    ensure!(read_ue(&mut bits)? <= 15, "Неверный номер SPS HEVC");
    let chroma = read_ue(&mut bits)?;
    ensure!(chroma <= 3, "Неверный формат цвета HEVC");
    let separate_plane = chroma == 3 && bits.read_flag()?;
    let width = u64::from(read_ue(&mut bits)?);
    let height = u64::from(read_ue(&mut bits)?);
    if bits.read_flag()? {
        let left = u64::from(read_ue(&mut bits)?);
        let right = u64::from(read_ue(&mut bits)?);
        let top = u64::from(read_ue(&mut bits)?);
        let bottom = u64::from(read_ue(&mut bits)?);
        let chroma_array = if separate_plane { 0 } else { chroma };
        let horizontal = if matches!(chroma_array, 1 | 2) { 2 } else { 1 };
        let vertical = if chroma_array == 1 { 2 } else { 1 };
        ensure!(
            (left + right) * horizontal < width && (top + bottom) * vertical < height,
            "Обрезка SPS HEVC выходит за границы кадра"
        );
    }
    ensure!(
        read_ue(&mut bits)? <= 8 && read_ue(&mut bits)? <= 8,
        "Неверная глубина цвета HEVC"
    );
    Ok((width, height))
}

fn h264_coded_size(unit: &[u8]) -> Result<(u64, u64)> {
    use h264_parser::{
        bitreader::BitReader,
        eg::{read_se, read_ue},
    };
    ensure!(unit.len() >= 4, "Короткий SPS H.264");
    let raw = h264_parser::nal::ebsp_to_rbsp(&unit[1..]);
    let mut bits = BitReader::new(&raw);
    let profile = bits.read_u8()?;
    bits.skip_bits(16)?;
    ensure!(read_ue(&mut bits)? <= 31, "Неверный номер SPS H.264");
    let mut chroma = 1;
    let mut separate_plane = false;
    if matches!(
        profile,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma = read_ue(&mut bits)?;
        ensure!(chroma <= 3, "Неверный формат цвета H.264");
        if chroma == 3 {
            separate_plane = bits.read_flag()?;
        }
        ensure!(
            read_ue(&mut bits)? <= 6 && read_ue(&mut bits)? <= 6,
            "Неверная глубина цвета H.264"
        );
        bits.skip_bits(1)?;
        if bits.read_flag()? {
            for index in 0..if chroma == 3 { 12 } else { 8 } {
                if bits.read_flag()? {
                    let mut last_scale = 8;
                    let mut next_scale = 8;
                    for _ in 0..if index < 6 { 16 } else { 64 } {
                        if next_scale != 0 {
                            let delta = read_se(&mut bits)?;
                            ensure!((-128..=127).contains(&delta), "Неверный масштаб H.264");
                            next_scale = (last_scale + delta).rem_euclid(256);
                        }
                        if next_scale != 0 {
                            last_scale = next_scale;
                        }
                    }
                }
            }
        }
    }
    ensure!(read_ue(&mut bits)? <= 12, "Неверный номер кадра H.264");
    match read_ue(&mut bits)? {
        0 => ensure!(read_ue(&mut bits)? <= 12, "Неверный порядок H.264"),
        1 => {
            bits.skip_bits(1)?;
            read_se(&mut bits)?;
            read_se(&mut bits)?;
            let cycle = read_ue(&mut bits)?;
            ensure!(cycle <= 255, "Слишком длинный цикл H.264");
            for _ in 0..cycle {
                read_se(&mut bits)?;
            }
        }
        2 => {}
        _ => anyhow::bail!("Неверный порядок H.264"),
    }
    ensure!(
        read_ue(&mut bits)? <= 16,
        "Слишком много опорных кадров H.264"
    );
    bits.skip_bits(1)?;
    let width = (u64::from(read_ue(&mut bits)?) + 1) * 16;
    let height_units = (u64::from(read_ue(&mut bits)?) + 1) * 16;
    let progressive = bits.read_flag()?;
    let field_scale = if progressive { 1 } else { 2 };
    let height = height_units * field_scale;
    if !progressive {
        bits.skip_bits(1)?;
    }
    bits.skip_bits(1)?;
    if bits.read_flag()? {
        let left = u64::from(read_ue(&mut bits)?);
        let right = u64::from(read_ue(&mut bits)?);
        let top = u64::from(read_ue(&mut bits)?);
        let bottom = u64::from(read_ue(&mut bits)?);
        let (horizontal, vertical) = match if separate_plane { 0 } else { chroma } {
            0 => (1, 1),
            1 => (2, 2),
            2 => (2, 1),
            _ => (1, 1),
        };
        ensure!(
            (left + right) * horizontal < width && (top + bottom) * vertical * field_scale < height,
            "Обрезка SPS выходит за границы кадра"
        );
    }
    Ok((width, height))
}
