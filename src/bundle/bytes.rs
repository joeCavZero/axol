//! Numbers and texts as bytes, little-endian, and the CRC32 that finds what
//! changed in a file.

/// Why a `.axol` can't be read, for the end of an error message.
pub type AxolDamage = String;

/// Writes values one after the other.
#[derive(Debug, Default)]
pub struct AxolWriter {
    pub bytes: Vec<u8>,
}

impl AxolWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    pub fn bool(&mut self, value: bool) {
        self.u8(u8::from(value));
    }

    pub fn u32(&mut self, value: u32) {
        self.bytes.extend(value.to_le_bytes());
    }

    pub fn u64(&mut self, value: u64) {
        self.bytes.extend(value.to_le_bytes());
    }

    /// A count or an index, in 32 bits.
    pub fn size(&mut self, value: usize) -> Result<(), String> {
        match u32::try_from(value) {
            Ok(value) => {
                self.u32(value);
                Ok(())
            }

            Err(_) => Err(format!("{value} does not fit in 32 bits")),
        }
    }

    /// Bytes, after how many they are.
    pub fn blob(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.size(bytes.len())?;
        self.bytes.extend(bytes);

        Ok(())
    }

    pub fn text(&mut self, text: &str) -> Result<(), String> {
        self.blob(text.as_bytes())
    }
}

/// Reads what an `AxolWriter` wrote. The bytes may be anything: a read past
/// the end is an error, and no size read from them reserves memory.
#[derive(Debug)]
pub struct AxolReader<'a> {
    rest: &'a [u8],
}

impl<'a> AxolReader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { rest: bytes }
    }

    pub fn take(&mut self, count: usize) -> Result<&'a [u8], AxolDamage> {
        match self.rest.split_at_checked(count) {
            Some((taken, rest)) => {
                self.rest = rest;
                Ok(taken)
            }

            None => Err("it ends too early".to_string()),
        }
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], AxolDamage> {
        let mut array = [0; N];
        array.copy_from_slice(self.take(N)?);

        Ok(array)
    }

    pub fn u8(&mut self) -> Result<u8, AxolDamage> {
        Ok(u8::from_le_bytes(self.array()?))
    }

    pub fn bool(&mut self) -> Result<bool, AxolDamage> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(format!("{other} is not a boolean")),
        }
    }

    pub fn u32(&mut self) -> Result<u32, AxolDamage> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub fn u64(&mut self) -> Result<u64, AxolDamage> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    pub fn size(&mut self) -> Result<usize, AxolDamage> {
        let value = self.u32()?;

        usize::try_from(value).map_err(|_| format!("{value} is too big for this system"))
    }

    pub fn blob(&mut self) -> Result<&'a [u8], AxolDamage> {
        let size = self.size()?;

        self.take(size)
    }

    pub fn text(&mut self) -> Result<String, AxolDamage> {
        match std::str::from_utf8(self.blob()?) {
            Ok(text) => Ok(text.to_string()),
            Err(_) => Err("a text is not valid UTF-8".to_string()),
        }
    }

    /// Fails if something is left.
    pub fn finish(self) -> Result<(), AxolDamage> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(format!("{} bytes are left over", self.rest.len()))
        }
    }
}

const CRC_TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut index = 0;

    while index < 256 {
        let mut value = index as u32;
        let mut bit = 0;

        while bit < 8 {
            value = if value & 1 == 1 {
                (value >> 1) ^ 0xEDB8_8320
            } else {
                value >> 1
            };
            bit += 1;
        }

        table[index] = value;
        index += 1;
    }

    table
};

/// The CRC32 of zip and PNG, computed as the bytes come.
#[derive(Debug, Clone, Copy)]
pub struct AxolCrc32(u32);

impl Default for AxolCrc32 {
    fn default() -> Self {
        Self(u32::MAX)
    }
}

impl AxolCrc32 {
    pub fn of(bytes: &[u8]) -> u32 {
        let mut crc = Self::default();
        crc.add(bytes);
        crc.value()
    }

    pub fn add(&mut self, bytes: &[u8]) {
        for byte in bytes {
            let index = (self.0 ^ u32::from(*byte)) & 0xFF;
            self.0 = (self.0 >> 8) ^ CRC_TABLE[index as usize];
        }
    }

    pub fn value(self) -> u32 {
        !self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_is_the_one_of_zip() {
        assert_eq!(AxolCrc32::of(b""), 0);
        assert_eq!(AxolCrc32::of(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn values_round_trip() {
        let mut writer = AxolWriter::new();
        writer.u8(7);
        writer.bool(true);
        writer.u32(1 << 30);
        writer.u64(u64::MAX - 1);
        writer.text("ação").unwrap();

        let mut reader = AxolReader::new(&writer.bytes);
        assert_eq!(reader.u8(), Ok(7));
        assert_eq!(reader.bool(), Ok(true));
        assert_eq!(reader.u32(), Ok(1 << 30));
        assert_eq!(reader.u64(), Ok(u64::MAX - 1));
        assert_eq!(reader.text().as_deref(), Ok("ação"));
        reader.finish().unwrap();
    }

    #[test]
    fn sizes_past_the_end_are_errors() {
        let bytes = u32::MAX.to_le_bytes();

        assert!(AxolReader::new(&bytes).text().is_err());
        assert!(AxolReader::new(&bytes).u64().is_err());
        assert!(AxolReader::new(&bytes).finish().is_err());
    }
}
