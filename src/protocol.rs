use num_enum::{IntoPrimitive, TryFromPrimitive};

pub const START_BYTE: u8 = 0x5A;

#[derive(Debug, Eq, PartialEq, IntoPrimitive, TryFromPrimitive)]
#[repr(u8)]
pub enum FramingPacketType {
    /// The previous packet was received successfully; the sending of more packets is allowed.
    Ack = 0xA1,

    /// The previous packet was corrupted and must be re-sent.
    Nak = 0xA2,

    /// Data phase is being aborted.
    AckAbort = 0xA3,

    /// The framing packet contains a command packet payload.
    Command = 0xA4,

    /// The framing packet contains a data packet payload.
    Data = 0xA5,

    /// Sent to verify the other side is alive. Also used for UART autobaud.
    Ping = 0xA6,

    /// A response to Ping; contains the framing protocol version number and options.
    PingResponse = 0xA7,
}
