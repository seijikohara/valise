# Test archives

The archives in the folder come from the test suite of
[libarchive 3.7.4](https://github.com/libarchive/libarchive/tree/v3.7.4/libarchive/test).
macOS has no program that creates archives in the formats of the files.

| File | Original name | Password |
| --- | --- | --- |
| `aes256.zip` | `test_read_format_zip_winzip_aes256.zip` | `password` |
| `bcj2.7z` | `test_read_format_7zip_bcj2_lzma2_1.7z` | |
| `encrypted-names.7z` | `test_read_format_7zip_encryption_header.7z` | `12345678` |
| `gzip.rpm` | `test_read_format_cpio_svr4_gzip_rpm.rpm` | |
| `lh7.lzh` | `test_read_format_lha_lh7.lzh` | |
| `lzx.cab` | `test_read_format_cab_3.cab` | |
| `rar4.rar` | `test_read_format_rar.rar` | |
| `rar4-encrypted.rar` | `test_read_format_rar_encryption_data.rar` | not supported |
| `rar4-encrypted-names.rar` | `test_read_format_rar_encryption_header.rar` | not supported |
| `rar4-unicode.rar` | `test_read_format_rar_unicode.rar` | |
| `rar5-hard-link.rar` | `test_read_format_rar5_hardlink.rar` | |
| `rar5-links.rar` | `test_read_format_rar5_symlink.rar` | |
| `rar5-solid.rar` | `test_read_format_rar5_multiple_files_solid.rar` | |
| `shift-jis.cab` | `test_read_format_cab_filename_cp932.cab` | |
| `shift-jis.lzh` | `test_read_format_lha_filename_cp932.lzh` | |
| `strong-encryption.zip` | `test_read_format_zip_encryption_data.zip` | not supported |
| `unicode-path.zip` | `test_read_format_zip_7075_utf8_paths.zip` | |
| `volumes.part*.rar` | `test_rar_multivolume_single_file.part*.rar` | |

## License

Copyright (c) 2003-2018 Tim Kientzle and the libarchive contributors.
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:

1. Redistributions of source code must retain the above copyright
   notice, this list of conditions and the following disclaimer
   in this position and unchanged.
2. Redistributions in binary form must reproduce the above copyright
   notice, this list of conditions and the following disclaimer in the
   documentation and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE AUTHOR(S) ``AS IS'' AND ANY EXPRESS OR
IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES
OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED.
IN NO EVENT SHALL THE AUTHOR(S) BE LIABLE FOR ANY DIRECT, INDIRECT,
INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT
NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF
THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
