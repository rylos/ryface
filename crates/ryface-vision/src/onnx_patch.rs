//! Minimal ONNX protobuf wire rewriters used by the optional ONNX Runtime backend:
//!
//! - [`patch_yunet_input_shape`]: the 2023mar YuNet export hardcodes `640×640` in every
//!   intermediate `value_info` and output tensor. Dropping `value_info` and rewriting the
//!   input tensor shape lets ONNX Runtime run YuNet at the camera's own resolution
//!   (matching `tract`'s `with_ignore_value_info`).
//! - [`strip_initializer_inputs`]: the 2021dec SFace export lists its 174 weight
//!   initializers in `graph.input`, which prevents ONNX Runtime from folding BatchNorm
//!   into Conv. Removing initializers from `graph.input` enables full constant folding
//!   with identical numerical outputs.

use std::collections::HashSet;

#[derive(Clone)]
enum WireVal<'a> {
    Varint(u64),
    Fixed64(&'a [u8]),
    Bytes(Vec<u8>),
    Fixed32(&'a [u8]),
}

fn read_varint(buf: &[u8], mut i: usize) -> Option<(u64, usize)> {
    let mut val = 0u64;
    let mut shift = 0u32;
    while i < buf.len() && shift < 64 {
        let b = buf[i];
        i += 1;
        val |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Some((val, i));
        }
        shift += 7;
    }
    None
}

fn write_varint(mut val: u64, out: &mut Vec<u8>) {
    loop {
        let b = (val & 0x7f) as u8;
        val >>= 7;
        if val != 0 {
            out.push(b | 0x80);
        } else {
            out.push(b);
            return;
        }
    }
}

fn parse_fields(buf: &[u8]) -> Option<Vec<(u32, WireVal<'_>)>> {
    let mut fields = Vec::new();
    let mut i = 0usize;
    while i < buf.len() {
        let (tag, next) = read_varint(buf, i)?;
        i = next;
        let fnum = (tag >> 3) as u32;
        match tag & 7 {
            0 => {
                let (v, next) = read_varint(buf, i)?;
                i = next;
                fields.push((fnum, WireVal::Varint(v)));
            }
            1 => {
                let end = i.checked_add(8)?;
                if end > buf.len() {
                    return None;
                }
                fields.push((fnum, WireVal::Fixed64(&buf[i..end])));
                i = end;
            }
            2 => {
                let (len, next) = read_varint(buf, i)?;
                i = next;
                let len = usize::try_from(len).ok()?;
                let end = i.checked_add(len)?;
                if end > buf.len() {
                    return None;
                }
                fields.push((fnum, WireVal::Bytes(buf[i..end].to_vec())));
                i = end;
            }
            5 => {
                let end = i.checked_add(4)?;
                if end > buf.len() {
                    return None;
                }
                fields.push((fnum, WireVal::Fixed32(&buf[i..end])));
                i = end;
            }
            _ => return None,
        }
    }
    Some(fields)
}

fn encode_fields(fields: &[(u32, WireVal<'_>)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (fnum, val) in fields {
        let wtype = match val {
            WireVal::Varint(_) => 0u64,
            WireVal::Fixed64(_) => 1,
            WireVal::Bytes(_) => 2,
            WireVal::Fixed32(_) => 5,
        };
        write_varint((u64::from(*fnum) << 3) | wtype, &mut out);
        match val {
            WireVal::Varint(v) => write_varint(*v, &mut out),
            WireVal::Fixed64(b) | WireVal::Fixed32(b) => out.extend_from_slice(b),
            WireVal::Bytes(b) => {
                write_varint(b.len() as u64, &mut out);
                out.extend_from_slice(b);
            }
        }
    }
    out
}

fn patch_shape(shape_buf: &[u8], new_dims: Option<&[u64]>) -> Option<Vec<u8>> {
    // TensorShapeProto: repeated Dimension dim = 1
    let dims = parse_fields(shape_buf)?;
    let mut out = Vec::with_capacity(dims.len());
    let mut idx = 0usize;
    for (fnum, val) in dims {
        if fnum == 1
            && let WireVal::Bytes(_) = val
        {
            let dim_bytes = match new_dims.and_then(|d| d.get(idx).copied()) {
                Some(v) => encode_fields(&[(1, WireVal::Varint(v))]),
                // Empty Dimension message = unconstrained dynamic dimension in ONNX.
                None => Vec::new(),
            };
            out.push((1, WireVal::Bytes(dim_bytes)));
            idx += 1;
        } else {
            out.push((fnum, val));
        }
    }
    Some(encode_fields(&out))
}

fn patch_value_info(vi_buf: &[u8], new_dims: Option<&[u64]>) -> Option<Vec<u8>> {
    // ValueInfoProto: type = 2 -> TypeProto: tensor_type = 1 -> Tensor: shape = 2
    let fields = parse_fields(vi_buf)?;
    let mut out = Vec::with_capacity(fields.len());
    for (fnum, val) in fields {
        if fnum == 2
            && let WireVal::Bytes(type_buf) = val
        {
            let t_fields = parse_fields(&type_buf)?;
            let mut t_out = Vec::with_capacity(t_fields.len());
            for (tf, tv) in t_fields {
                if tf == 1
                    && let WireVal::Bytes(tt_buf) = tv
                {
                    let tt_fields = parse_fields(&tt_buf)?;
                    let mut tt_out = Vec::with_capacity(tt_fields.len());
                    for (ttf, ttv) in tt_fields {
                        if ttf == 2
                            && let WireVal::Bytes(shape_buf) = ttv
                        {
                            tt_out.push((2, WireVal::Bytes(patch_shape(&shape_buf, new_dims)?)));
                        } else {
                            tt_out.push((ttf, ttv));
                        }
                    }
                    t_out.push((1, WireVal::Bytes(encode_fields(&tt_out))));
                } else {
                    t_out.push((tf, tv));
                }
            }
            out.push((2, WireVal::Bytes(encode_fields(&t_out))));
        } else {
            out.push((fnum, val));
        }
    }
    Some(encode_fields(&out))
}

fn field_bytes<'a>(fields: &'a [(u32, WireVal<'a>)], num: u32) -> Option<&'a [u8]> {
    fields.iter().find_map(|(f, v)| {
        if *f == num
            && let WireVal::Bytes(b) = v
        {
            Some(b.as_slice())
        } else {
            None
        }
    })
}

/// Rewrites YuNet's ONNX input shape to `[1, 3, height, width]` and clears static
/// intermediate/output shapes so ONNX Runtime infers them for the requested resolution.
pub(crate) fn patch_yunet_input_shape(model: &[u8], height: u64, width: u64) -> Option<Vec<u8>> {
    let m_fields = parse_fields(model)?;
    let dims = [1, 3, height, width];
    let mut m_out = Vec::with_capacity(m_fields.len());
    for (fnum, val) in m_fields {
        if fnum == 7
            && let WireVal::Bytes(graph_buf) = val
        {
            let g_fields = parse_fields(&graph_buf)?;
            let mut g_out = Vec::with_capacity(g_fields.len());
            for (gf, gv) in g_fields {
                match (gf, gv) {
                    (13, _) => continue, // drop value_info
                    (11, WireVal::Bytes(vi)) => {
                        g_out.push((11, WireVal::Bytes(patch_value_info(&vi, Some(&dims))?)));
                    }
                    (12, WireVal::Bytes(vi)) => {
                        g_out.push((12, WireVal::Bytes(patch_value_info(&vi, None)?)));
                    }
                    (other, v) => g_out.push((other, v)),
                }
            }
            m_out.push((7, WireVal::Bytes(encode_fields(&g_out))));
        } else {
            m_out.push((fnum, val));
        }
    }
    Some(encode_fields(&m_out))
}

/// Removes weight initializer entries duplicated in `GraphProto.input` so ONNX Runtime
/// treats weights as constants and folds BatchNorm into Conv.
pub(crate) fn strip_initializer_inputs(model: &[u8]) -> Option<Vec<u8>> {
    let m_fields = parse_fields(model)?;
    let mut m_out = Vec::with_capacity(m_fields.len());
    for (fnum, val) in m_fields {
        if fnum == 7
            && let WireVal::Bytes(graph_buf) = val
        {
            let g_fields = parse_fields(&graph_buf)?;
            let mut init_names: HashSet<Vec<u8>> = HashSet::new();
            for (gf, gv) in &g_fields {
                if *gf == 5
                    && let WireVal::Bytes(tensor_buf) = gv
                    && let Some(tf) = parse_fields(tensor_buf)
                    && let Some(name) = field_bytes(&tf, 8)
                {
                    init_names.insert(name.to_vec());
                }
            }
            let mut g_out = Vec::with_capacity(g_fields.len());
            for (gf, gv) in g_fields {
                if gf == 11
                    && let WireVal::Bytes(ref vi_buf) = gv
                    && let Some(vf) = parse_fields(vi_buf)
                    && let Some(name) = field_bytes(&vf, 1)
                    && init_names.contains(name)
                {
                    continue;
                }
                g_out.push((gf, gv));
            }
            m_out.push((7, WireVal::Bytes(encode_fields(&g_out))));
        } else {
            m_out.push((fnum, val));
        }
    }
    Some(encode_fields(&m_out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patches_embedded_models() {
        let yunet = patch_yunet_input_shape(ryface_models::YUNET.bytes, 384, 640).expect("yunet");
        assert!(!yunet.is_empty());
        let sface = strip_initializer_inputs(ryface_models::SFACE.bytes).expect("sface");
        assert!(sface.len() < ryface_models::SFACE.bytes.len());
    }
}
