use crate::protocol::{FramingPacketType, START_BYTE};
use crate::transport::Transport;
use anyhow::{anyhow, bail, Context as _, Result};
use log::{info, warn};
use std::fmt;
use std::thread;
use std::time::Duration;

// TODO(jrreinhart): Replace anyhow errors with custom error types using thiserror.

/// Represents a connected target device running the NXP MCU bootloader.
pub struct Device<T: Transport> {
    transport: T,
}

impl<T: Transport> Device<T> {
    // ---------------------------------------------------------------------------------------------
    // Public API

    pub fn new(transport: T) -> Self {
        Device { transport }
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    pub fn init(&mut self) -> Result<()> {
        self.ping().context("Initial ping")?;

        Ok(())
    }

    pub fn ping(&mut self) -> Result<PingResponse> {
        // TODO: Check initialized
        self.write_ping()?;
        self.read_ping_response()
    }

    // ---------------------------------------------------------------------------------------------
    // Internal functions

    const READ_START_ATTEMPTS: usize = 10;

    /// Reads a packet which starts with a sync byte and a packet type.
    ///
    /// # Arguments
    ///
    /// * `size` - The size of the packet. Must be at least 2 as it includes
    ///   the start byte and packet type.
    fn read_sync_packet(&mut self, size: usize) -> Result<SyncPacket> {
        // The buffer must be at least two bytes:
        // * Start byte (0x5A)
        // * Packet type
        assert!(size >= 2);

        let mut buf: Vec<u8> = vec![0; size];

        // From 18.7.2.6.8 Host read ACK(5a,a1) packet timing restriction:
        // """
        // If not use the IRQ pin for the In-System Programming protocol, the host
        // needs to follow the below data fetching timing for ACK from the device.
        //
        // 1. After sending out the command, the host needs to wait for at least 100us
        //    before polling the start byte 0x5A of the ACK packet sent out by the
        //    device; If fetching data is not 0x5A, delay 100us, and do polling to
        //    reread 0x5A.
        // 2. For the ACK packet 0x5A, 0xA1, after the host receives the 0x5A, a 50us
        //    delay must add before fetching the 0xA1 from the device.
        // """
        //
        // The guidance above applies to ReadAck(), but we choose to apply it here to
        // any packet which starts with a sync byte.

        // First read the start byte.
        let start_buf = buf.get_mut(0..1).unwrap(); // length checked on entry
        'read_start: {
            for _attempt in 0..Self::READ_START_ATTEMPTS {
                if self.transport.is_polling() {
                    // Delay 100us before polling start byte (1.)
                    thread::sleep(Duration::from_micros(100));
                }

                self.transport
                    .read(start_buf)
                    .context("Reading start byte")?;

                match start_buf[0] {
                    START_BYTE => break 'read_start,
                    0 => (),
                    _ => {
                        warn!("Unexpected start byte: 0x{:02X}", start_buf[0]);
                    }
                }
            }
            bail!("Failed to read start byte");
        }

        // Read the packet type byte
        if self.transport.is_polling() {
            // Delay 50us before reading packet type byte (2.)
            thread::sleep(Duration::from_micros(50));
        }

        let packet_type_buf = buf.get_mut(1..2).unwrap(); // length checked on entry
        self.transport
            .read(packet_type_buf)
            .context("Reading packet type")?;

        if packet_type_buf[0] == START_BYTE {
            warn!("Duplicate start byte!");
            bail!("Uh oh, duplicate sync byte!");
        }

        // Read the remainder of the requested packet
        let rest = buf.get_mut(2..).unwrap(); // length checked on entry
        if rest.len() > 0 {
            self.transport
                .read(rest)
                .context("Reading rest of packet")?;
        }

        Ok(SyncPacket::new(buf))
    }

    /// Writes a ping packet to the device.
    fn write_ping(&mut self) -> Result<()> {
        let buf: [u8; 2] = [START_BYTE, FramingPacketType::Ping.into()];
        self.transport.write(&buf).context("Writing ping")
    }

    /// Reads a ping response packet from the device.
    fn read_ping_response(&mut self) -> Result<PingResponse> {
        const PING_RESPONSE_SIZE: usize = 10;
        let packet = self
            .read_sync_packet(PING_RESPONSE_SIZE)
            .context("Reading ping response")?;
        packet.check_packet_type(FramingPacketType::PingResponse)?;

        let _options = u16::from_le_bytes(packet.data[6..8].try_into().unwrap());
        let hdr_crc = u16::from_le_bytes(packet.data[8..10].try_into().unwrap());

        // Validate CRC
        let calc_crc = Crc::calculate(&packet.data[0..8]);
        if calc_crc != hdr_crc {
            // TODO: specific error
            bail!(
                "Ping response CRC (0x{:04X}) incorrect (expected 0x{:04X})",
                calc_crc,
                hdr_crc
            );
        }

        let response = PingResponse {
            protocol_name: packet.data[5] as char,
            protocol_major: packet.data[4],
            protocol_minor: packet.data[3],
            protocol_bugfix: packet.data[2],
        };
        info!("Got ping response: {}", response);
        Ok(response)
    }
}

struct SyncPacket {
    data: Vec<u8>,
}

impl SyncPacket {
    fn new(data: Vec<u8>) -> Self {
        assert!(data.len() >= 2);
        SyncPacket { data }
    }

    fn packet_type(&self) -> Result<FramingPacketType> {
        let ptype = self.data[1];
        FramingPacketType::try_from(ptype)
            .map_err(|_| anyhow!("Unknown packet type: 0x{:02X}", ptype))
    }

    fn check_packet_type(&self, expected: FramingPacketType) -> Result<()> {
        let actual = self.packet_type()?;
        if actual != expected {
            bail!(
                "Unexpected packet type: {:?}, expected {:?}",
                actual,
                expected
            );
        }
        Ok(())
    }
}

// RT500RM 18.7.2.6.4 CRC16 algorithm
// "The CRC is computed over each byte in the framing packet header, excluding the crc16 field
// itself, plus all of the payload bytes. The CRC algorithm is the XMODEM variant of CRC-16."
// poly=0x1021 init=0x0000 refin=false refout=false xorout=0x0000 check=0x31c3
type Crc = crc16::State<crc16::XMODEM>;

#[derive(Debug)]
pub struct PingResponse {
    protocol_name: char,
    protocol_major: u8,
    protocol_minor: u8,
    protocol_bugfix: u8,
}

impl fmt::Display for PingResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}{}.{}.{}",
            self.protocol_name, self.protocol_major, self.protocol_minor, self.protocol_bugfix
        )
    }
}

// -------------------------------------------------------------------------------------------------
// Tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::io;
    use test_log::test;

    #[derive(Default)]
    struct TestTransport {
        // Data is popped by read()
        // push_back(), pop_front()
        read_q: VecDeque<u8>,

        // Data is pushed by write()
        // push_back(), pop_front()
        write_q: VecDeque<u8>,
    }

    impl TestTransport {
        pub fn new() -> Self {
            TestTransport::default()
        }

        // Read

        pub fn push_for_read(&mut self, buf: &[u8]) {
            for b in buf {
                self.read_q.push_back(*b);
            }
        }

        pub fn push_ack(&mut self) {
            self.push_for_read(&[0x00, 0x00, 0x5a, 0xa1]); // Ack
        }

        // Write

        pub fn take_written(&mut self, n: usize) -> Result<Vec<u8>> {
            if n > self.write_q.len() {
                bail!(
                    "Failed to take {} bytes from write queue; only {} avail: {:X?}",
                    n,
                    self.write_q.len(),
                    self.write_q
                );
            }
            Ok(self.write_q.drain(0..n).collect::<Vec<u8>>())
        }

        pub fn assert_written(&mut self, expected: &[u8]) {
            let ack = self.take_written(expected.len()).unwrap();
            assert_eq!(ack, expected);
        }
    }

    impl Transport for TestTransport {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<()> {
            assert_ne!(buf.len(), 0);
            for i in 0..buf.len() {
                buf[i] = self.read_q.pop_front().ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::Other,
                        format!("read_q empty at {}/{}", i, buf.len()),
                    )
                })?;
            }
            Ok(())
        }

        fn write(&mut self, buf: &[u8]) -> io::Result<()> {
            assert_ne!(buf.len(), 0);
            for b in buf {
                self.write_q.push_back(*b);
            }
            Ok(())
        }

        fn is_polling(&self) -> bool {
            // TODO: Test non-polling? Maybe it doesn't really matter, since we're not verifying
            // the timing is adhered to in these tests.
            true
        }
    }

    #[test]
    fn read_sync_packet_works() -> Result<()> {
        let mut device = Device::new(TestTransport::new());
        device.transport_mut().push_ack();

        let packet = device.read_sync_packet(2)?;
        packet.check_packet_type(FramingPacketType::Ack)?;

        Ok(())
    }

    #[test]
    fn read_sync_packet_handles_bad_start_byte() -> Result<()> {
        let mut device = Device::new(TestTransport::new());
        device
            .transport_mut()
            .push_for_read(&[0x66; Device::<TestTransport>::READ_START_ATTEMPTS]);

        let result = device.read_sync_packet(2);
        assert!(result.is_err());
        // TODO: Assert specific error

        Ok(())
    }

    #[test]
    fn read_sync_packet_handles_duplicate_start() -> Result<()> {
        let mut device = Device::new(TestTransport::new());
        device
            .transport_mut()
            .push_for_read(&[0x00, 0x00, 0x5a, 0x5a]);

        let result = device.read_sync_packet(2);
        assert!(result.is_err());
        // TODO: Assert specific error

        Ok(())
    }

    #[test]
    fn ping_works() -> Result<()> {
        let mut device = Device::new(TestTransport::new());

        // RT500RM Figure 56. Ping Packet Protocol Sequence
        device
            .transport_mut()
            .push_for_read(&[0x5a, 0xa7, 0x00, 0x02, 0x01, 0x50, 0x00, 0x00, 0xaa, 0xea]);

        let resp = device.ping()?;

        device.transport_mut().assert_written(&[0x5a, 0xa6]);

        assert_eq!(resp.protocol_name, 'P');
        assert_eq!(resp.protocol_major, 1);
        assert_eq!(resp.protocol_minor, 2);
        assert_eq!(resp.protocol_bugfix, 0);

        Ok(())
    }

    #[test]
    fn ping_detects_bad_crc() -> Result<()> {
        let mut device = Device::new(TestTransport::new());

        // RT500RM Figure 56. Ping Packet Protocol Sequence
        device
            .transport_mut()
            .push_for_read(&[0x5a, 0xa7, 0x00, 0x02, 0x01, 0x50, 0x00, 0x00, 0xdd, 0xba]);

        let result = device.ping();
        assert!(result.is_err());
        // TODO: Assert specific error

        Ok(())
    }
}
