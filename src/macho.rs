//! Port of the parts of `cmMachO` that `file(READ_MACHO)` uses.

const MH_MAGIC: u32 = 0xfeed_face;
const MH_MAGIC_64: u32 = 0xfeed_facf;
const FAT_MAGIC: u32 = 0xcafe_babe;
const CPU_TYPE_ARM: i32 = 12;
const CPU_SUBTYPE_MULTIPLE: i32 = -1;

/// `NXArchInfo` from `<mach-o/arch.h>`.
#[repr(C)]
struct ArchInfo {
    name: *const libc::c_char,
    cpu_type: i32,
    cpu_subtype: i32,
    byte_order: i32,
    description: *const libc::c_char,
}

unsafe extern "C" {
    fn NXGetArchInfoFromCpuType(cpu_type: i32, cpu_subtype: i32) -> *const ArchInfo;
}

fn word(data: &[u8], offset: usize) -> Option<[u8; 4]> {
    data.get(offset..offset.checked_add(4)?)?.try_into().ok()
}

/// CPU type and subtype of the Mach-O file at an offset, when its load
/// commands are complete.
fn header(data: &[u8], offset: usize) -> Option<(i32, i32)> {
    let magic = word(data, offset)?;
    let big = match (u32::from_le_bytes(magic), u32::from_be_bytes(magic)) {
        (MH_MAGIC | MH_MAGIC_64, _) => false,
        (_, MH_MAGIC | MH_MAGIC_64) => true,
        _ => return None,
    };
    let read = |at: usize| {
        let bytes = word(data, at)?;
        Some(if big {
            u32::from_be_bytes(bytes)
        } else {
            u32::from_le_bytes(bytes)
        })
    };
    let size = if read(offset)? == MH_MAGIC_64 { 32 } else { 28 };
    data.get(offset..offset + size)?;
    let (count, total) = (read(offset + 16)?, read(offset + 20)?);
    let mut at = offset + size;
    let mut sum = 0_u32;
    for _ in 0..count {
        read(at)?;
        let length = read(at + 4)?;
        data.get(at..at.checked_add(length as usize)?)?;
        // A command shorter than its own header would never advance.
        if length == 0 {
            return None;
        }
        sum = sum.wrapping_add(length);
        at += length as usize;
    }
    (sum == total).then_some((read(offset + 4)? as i32, read(offset + 8)? as i32))
}

/// `cmMachO::GetArchitectures` and `cmMachO::GetErrorMessage`, or `None` when
/// the file is not `cmMachO::Valid`.
pub fn architectures(file: &str) -> Option<(Vec<String>, Option<&'static str>)> {
    let data = std::fs::read(crate::bytes::path(file)).ok()?;
    let magic = word(&data, 0)?;
    let mut headers = Vec::new();
    let mut error = None;
    if u32::from_be_bytes(magic) == FAT_MAGIC || u32::from_le_bytes(magic) == FAT_MAGIC {
        let count = u32::from_be_bytes(word(&data, 4)?) as usize;
        data.get(8..count.checked_mul(20)?.checked_add(8)?)?;
        for index in 0..count {
            let offset = u32::from_be_bytes(word(&data, 8 + index * 20 + 8)?) as usize;
            // Upstream stops at the first unreadable slice and reports it.
            let Some(found) = header(&data, offset) else {
                error = Some(if word(&data, offset).is_some() {
                    "Failed to read Mach-O header."
                } else {
                    "Error reading Mach-O identification."
                });
                break;
            };
            headers.push(found);
        }
    } else {
        headers.extend(header(&data, 0));
    }
    if headers.is_empty() {
        return None;
    }
    let name = |(cpu_type, subtype): (i32, i32)| {
        let subtype = if cpu_type & CPU_TYPE_ARM != 0 {
            subtype
        } else {
            CPU_SUBTYPE_MULTIPLE
        };
        // SAFETY: the function takes plain integers and returns null or a
        // pointer into a static table whose names are C strings.
        unsafe {
            let info = NXGetArchInfoFromCpuType(cpu_type, subtype);
            if info.is_null() {
                return "unknown".to_owned();
            }
            std::ffi::CStr::from_ptr((*info).name)
                .to_string_lossy()
                .into_owned()
        }
    };
    Some((headers.into_iter().map(name).collect(), error))
}
