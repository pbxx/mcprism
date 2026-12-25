# Third-party notices for the headless prototype

The LAN discovery and Bedrock transfer implementations and fixtures draw on
[NetherNetProxy v0.2.1, revision 2dd77a2](https://github.com/FlowLabsWorks/NetherNetProxy/tree/2dd77a2c34402c264b5da4b495ce7adc0a32b390).
The upstream [notices](https://github.com/FlowLabsWorks/NetherNetProxy/blob/2dd77a2c34402c264b5da4b495ce7adc0a32b390/THIRD_PARTY_NOTICES.md)
credit [df-mc/nethernet-spec](https://github.com/df-mc/nethernet-spec) and
[df-mc/go-nethernet](https://github.com/df-mc/go-nethernet) (MIT) as protocol
references, and [gophertunnel](https://github.com/Sandertv/gophertunnel) (MIT)
as the listener used to capture the Bedrock protocol data.

The WebRTC driver uses the Apache-2.0
[`nethernet` crate](https://docs.rs/crate/nethernet/0.1.1) and its `rtc` stack.
See `Cargo.lock` for the resolved dependencies. A packaged candidate will
need the full transitive dependency notices.

## NetherNetProxy license

MIT License

Copyright (c) 2026 FlowLabsWorks

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
