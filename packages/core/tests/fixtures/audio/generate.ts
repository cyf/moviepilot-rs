// Run with Node 24: node generate.ts /absolute/path/to/ffmpeg
import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const directory = dirname(fileURLToPath(import.meta.url))
const executable = process.argv[2]
if (!executable) throw new Error('Pass an FFmpeg executable path')
const fields = [
  ['title', 'Silence 夜曲'],
  ['artist', 'Fixture Artist'],
  ['album_artist', 'Fixture Album Artist'],
  ['album', 'Fixture Album 夜曲'],
  ['track', '3/7'],
  ['disc', '2/3'],
  ['date', '2026'],
  ['isrc', 'USAAA2600001'],
  ['MUSICBRAINZ_TRACKID', '11111111-1111-4111-8111-111111111111'],
  ['MUSICBRAINZ_ALBUMID', '22222222-2222-4222-8222-222222222222'],
  ['MUSICBRAINZ_RELEASEGROUPID', '33333333-3333-4333-8333-333333333333'],
  ['MUSICBRAINZ_RELEASETRACKID', '44444444-4444-4444-8444-444444444444'],
]
const samples: [string, string[]][] = [
  ['flac-16-44100.flac', ['-ar', '44100', '-c:a', 'flac', '-sample_fmt', 's16']],
  ['flac-24-96000.flac', ['-ar', '96000', '-c:a', 'flac', '-sample_fmt', 's32']],
  ['mp3-cbr.mp3', ['-ar', '44100', '-c:a', 'libmp3lame', '-b:a', '128k']],
  ['mp3-vbr.mp3', ['-ar', '44100', '-c:a', 'libmp3lame', '-q:a', '4']],
  ['aac.m4a', ['-ar', '44100', '-c:a', 'aac', '-b:a', '128k', '-movflags', 'use_metadata_tags']],
  ['alac.m4a', ['-ar', '44100', '-c:a', 'alac', '-sample_fmt', 's16p', '-movflags', 'use_metadata_tags']],
  ['pcm-16-44100.wav', ['-ar', '44100', '-c:a', 'pcm_s16le']],
  ['pcm-16-44100.aiff', ['-ar', '44100', '-c:a', 'pcm_s16be']],
  ['vorbis.ogg', ['-ar', '44100', '-c:a', 'libvorbis', '-q:a', '4']],
  ['opus.opus', ['-ar', '44100', '-c:a', 'libopus', '-b:a', '96k']],
]
for (const [filename, options] of samples) {
  const result = spawnSync(
    executable,
    [
      '-hide_banner',
      '-loglevel',
      'error',
      '-y',
      '-f',
      'lavfi',
      '-i',
      'anullsrc=r=44100:cl=stereo',
      '-t',
      '1.5',
      ...options,
      ...fields.flatMap(([key, value]) => ['-metadata', `${key}=${value}`]),
      join(directory, filename),
    ],
    { encoding: 'utf8' },
  )
  if (result.status !== 0) throw new Error(result.stderr || String(result.error))
}

// Replace Vorbis comments to represent two actual ARTIST values, not a joined
// display string. FLAC metadata is independent of the encoded audio frames.
for (const filename of ['flac-16-44100.flac', 'flac-24-96000.flac']) {
  const file = readFileSync(join(directory, filename))
  const comments = fields.map(
    ([key, value]) =>
      `${key === 'track' ? 'TRACKNUMBER' : key === 'disc' ? 'DISCNUMBER' : key === 'album_artist' ? 'ALBUMARTIST' : key.toUpperCase()}=${value}`,
  )
  comments.push('ARTIST=合作艺人', 'COMPOSER=Fixture Composer')
  const vendor = Buffer.from('MoviePilot generated CC0 fixture', 'utf8')
  const sized = (value: Buffer): Buffer => {
    const size = Buffer.alloc(4)
    size.writeUInt32LE(value.length)
    return Buffer.concat([size, value])
  }
  const count = Buffer.alloc(4)
  count.writeUInt32LE(comments.length)
  const payload = Buffer.concat([sized(vendor), count, ...comments.map((value) => sized(Buffer.from(value, 'utf8')))])
  const blocks: Buffer[] = [file.subarray(0, 4)]
  let offset = 4
  for (;;) {
    const header = Buffer.from(file.subarray(offset, offset + 4))
    const length = header.readUIntBE(1, 3)
    const last = Boolean(header[0] & 0x80)
    if ((header[0] & 0x7f) === 4) {
      header.writeUIntBE(payload.length, 1, 3)
      blocks.push(header, payload)
    } else {
      blocks.push(file.subarray(offset, offset + 4 + length))
    }
    offset += 4 + length
    if (last) break
  }
  blocks.push(file.subarray(offset))
  writeFileSync(join(directory, filename), Buffer.concat(blocks))
}

// FFmpeg cannot encode Monkey's Audio. Synthesize a Lofty-readable MAC v3990
// descriptor/header for 1.5 s of 16-bit/44.1 kHz stereo with no compressed frames.
const ape = Buffer.alloc(256)
ape.write('MAC ', 0)
ape.writeUInt16LE(3990, 4)
ape.writeUInt16LE(0, 6) // alignment padding before nDescriptorBytes
ape.writeUInt32LE(52, 8)
ape.writeUInt32LE(24, 12)
ape.writeUInt16LE(2000, 52)
ape.writeUInt16LE(0, 54)
ape.writeUInt32LE(294_912, 56)
ape.writeUInt32LE(66_150, 60)
ape.writeUInt32LE(1, 64)
ape.writeUInt16LE(16, 68)
ape.writeUInt16LE(2, 70)
ape.writeUInt32LE(44_100, 72)
writeFileSync(join(directory, 'ape-16-44100.ape'), ape)

// Minimal DSF container header. Lofty 0.24.0 has no DSD reader, so probes stay unsupported.
const dsf = Buffer.alloc(92)
dsf.write('DSD ', 0)
dsf.writeBigUInt64LE(28n, 4)
dsf.writeBigUInt64LE(92n, 12)
dsf.writeBigUInt64LE(0n, 20)
dsf.write('fmt ', 28)
dsf.writeBigUInt64LE(52n, 32)
dsf.writeUInt32LE(1, 40)
dsf.writeUInt32LE(0, 44)
dsf.writeUInt32LE(2, 48)
dsf.writeUInt32LE(2, 52)
dsf.writeUInt32LE(2_822_400, 56)
dsf.writeUInt32LE(1, 60)
dsf.writeBigUInt64LE(44_100n, 64)
dsf.writeUInt32LE(4096, 72)
dsf.writeUInt32LE(0, 76)
dsf.write('data', 80)
dsf.writeBigUInt64LE(12n, 84)
writeFileSync(join(directory, 'dsd-unsupported.dsf'), dsf)

const names = [
  'aac.m4a',
  'alac.m4a',
  'ape-16-44100.ape',
  'dsd-unsupported.dsf',
  'flac-16-44100.flac',
  'flac-24-96000.flac',
  'mp3-cbr.mp3',
  'mp3-vbr.mp3',
  'opus.opus',
  'pcm-16-44100.aiff',
  'pcm-16-44100.wav',
  'vorbis.ogg',
]
for (const name of names) {
  const digest = createHash('sha256')
    .update(readFileSync(join(directory, name)))
    .digest('hex')
  console.log(`${digest}  ${name}`)
}
