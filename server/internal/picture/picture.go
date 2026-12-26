// Package picture removes personal data from images without decoding their pixels.
package picture

import (
	"bufio"
	"bytes"
	"encoding/binary"
	"errors"
	"io"
	"slices"
)

// The formats that Clean understands.
const (
	JPEG = "image/jpeg"
	PNG  = "image/png"
	GIF  = "image/gif"
	WebP = "image/webp"
)

// SniffLength is how many bytes Detect needs.
const SniffLength = 12

// ErrInvalid reports a file that starts like an image but cannot be read as one, so
// its personal data cannot be found either.
var ErrInvalid = errors.New("damaged image")

// Info describes the image as a viewer displays it, after applying its orientation.
type Info struct{ Width, Height int }

// Detect names the image format from the first bytes, or returns an empty string.
func Detect(head []byte) string {
	switch {
	case bytes.HasPrefix(head, []byte{0xff, 0xd8, 0xff}):
		return JPEG
	case bytes.HasPrefix(head, []byte(pngSignature)):
		return PNG
	case bytes.HasPrefix(head, []byte("GIF87a")), bytes.HasPrefix(head, []byte("GIF89a")):
		return GIF
	case len(head) >= SniffLength && string(head[:4]) == "RIFF" && string(head[8:12]) == "WEBP":
		return WebP
	}
	return ""
}

// Clean copies one image and leaves out location, camera, and author data, comments,
// embedded previews, and everything after the end of the image. It keeps the pixels,
// color profile, animation, and orientation.
func Clean(dst io.Writer, src io.Reader, format string) (Info, error) {
	c := &cleaner{r: bufio.NewReaderSize(src, 64<<10), w: bufio.NewWriterSize(dst, 64<<10), orientation: 1}
	var err error
	switch format {
	case JPEG:
		err = c.jpeg()
	case PNG:
		err = c.png()
	case GIF:
		err = c.gif()
	case WebP:
		err = c.webp()
	default:
		err = ErrInvalid
	}
	if err == nil {
		err = c.w.Flush()
	}
	if errors.Is(err, io.EOF) || errors.Is(err, io.ErrUnexpectedEOF) {
		err = ErrInvalid
	}
	if err == nil && (c.info.Width == 0 || c.info.Height == 0) {
		err = ErrInvalid
	}
	if err != nil {
		return Info{}, err
	}
	// Orientations 5 to 8 turn the image by a quarter.
	if c.orientation >= 5 {
		c.info.Width, c.info.Height = c.info.Height, c.info.Width
	}
	return c.info, nil
}

type cleaner struct {
	r           *bufio.Reader
	w           *bufio.Writer
	info        Info
	orientation int
}

func (c *cleaner) read(n int) ([]byte, error) {
	data := make([]byte, n)
	_, err := io.ReadFull(c.r, data)
	return data, err
}

func (c *cleaner) write(parts ...[]byte) error {
	for _, part := range parts {
		if _, err := c.w.Write(part); err != nil {
			return err
		}
	}
	return nil
}

func (c *cleaner) copy(n int64) error {
	_, err := io.CopyN(c.w, c.r, n)
	return err
}

func (c *cleaner) skip(n int64) error {
	_, err := io.CopyN(io.Discard, c.r, n)
	return err
}

func (c *cleaner) jpeg() error {
	start, err := c.read(2)
	if err != nil {
		return err
	}
	if err := c.write(start); err != nil {
		return err
	}
	marker, err := c.jpegMarker()
	for err == nil {
		switch {
		case marker == 0xd9: // End of image. Phones append further images with their own data.
			return c.write([]byte{0xff, marker})
		case marker == 0x01, marker >= 0xd0 && marker <= 0xd7:
			err = c.write([]byte{0xff, marker})
		case marker == 0x00, marker == 0xd8:
			return ErrInvalid
		default:
			err = c.jpegSegment(marker)
		}
		if err != nil {
			return err
		}
		if marker == 0xda {
			marker, err = c.jpegScan()
		} else {
			marker, err = c.jpegMarker()
		}
	}
	return err
}

func (c *cleaner) jpegMarker() (byte, error) {
	b, err := c.r.ReadByte()
	if err == nil && b != 0xff {
		return 0, ErrInvalid
	}
	for err == nil && b == 0xff {
		b, err = c.r.ReadByte()
	}
	return b, err
}

func (c *cleaner) jpegSegment(marker byte) error {
	length, err := c.read(2)
	if err != nil {
		return err
	}
	size := int(binary.BigEndian.Uint16(length))
	if size < 2 {
		return ErrInvalid
	}
	data, err := c.read(size - 2)
	if err != nil {
		return err
	}
	keep := true
	switch {
	case marker == 0xe0:
		keep = bytes.HasPrefix(data, []byte("JFIF\x00"))
	case marker == 0xe1:
		keep = false
		if tiff, ok := bytes.CutPrefix(data, []byte("Exif\x00\x00")); ok && c.orientation == 1 {
			if c.orientation = tiffOrientation(tiff); c.orientation != 1 {
				data = append([]byte("Exif\x00\x00"), orientationTIFF(c.orientation)...)
				length = binary.BigEndian.AppendUint16(nil, uint16(len(data)+2))
				keep = true
			}
		}
	case marker == 0xe2:
		keep = bytes.HasPrefix(data, []byte("ICC_PROFILE\x00"))
	case marker == 0xee:
		// Without this segment, viewers invert the colors of some files.
		keep = bytes.HasPrefix(data, []byte("Adobe"))
	case marker >= 0xe3 && marker <= 0xef, marker == 0xfe:
		keep = false
	case marker >= 0xc0 && marker <= 0xcf && marker != 0xc4 && marker != 0xc8 && marker != 0xcc:
		if len(data) < 5 {
			return ErrInvalid
		}
		c.info = Info{Width: int(binary.BigEndian.Uint16(data[3:])), Height: int(binary.BigEndian.Uint16(data[1:]))}
	}
	if !keep {
		return nil
	}
	return c.write([]byte{0xff, marker}, length, data)
}

// jpegScan copies compressed data up to the next marker and returns that marker.
func (c *cleaner) jpegScan() (byte, error) {
	for {
		data, err := c.r.ReadSlice(0xff)
		if errors.Is(err, bufio.ErrBufferFull) {
			err = c.write(data)
			if err != nil {
				return 0, err
			}
			continue
		}
		if err != nil {
			return 0, err
		}
		if err := c.write(data[:len(data)-1]); err != nil {
			return 0, err
		}
		next := byte(0xff)
		for next == 0xff {
			if next, err = c.r.ReadByte(); err != nil {
				return 0, err
			}
		}
		if next != 0x00 && (next < 0xd0 || next > 0xd7) {
			return next, nil
		}
		if err := c.write([]byte{0xff, next}); err != nil {
			return 0, err
		}
	}
}

const pngSignature = "\x89PNG\r\n\x1a\n"

// pngChunks are the chunks that affect the picture. Text, time, and private chunks go.
var pngChunks = []string{
	"IHDR", "PLTE", "IDAT", "IEND", "tRNS", "cHRM", "gAMA", "iCCP", "sBIT", "sRGB", "cICP",
	"mDCV", "cLLI", "bKGD", "pHYs", "acTL", "fcTL", "fdAT",
}

func (c *cleaner) png() error {
	signature, err := c.read(len(pngSignature))
	if err != nil {
		return err
	}
	if err := c.write(signature); err != nil {
		return err
	}
	for first := true; ; first = false {
		header, err := c.read(8)
		if err != nil {
			return err
		}
		size, kind := int64(binary.BigEndian.Uint32(header)), string(header[4:])
		if size > 1<<31-1 || first != (kind == "IHDR") || first && size != 13 {
			return ErrInvalid
		}
		switch {
		case first:
			data, err := c.read(13 + 4)
			if err != nil {
				return err
			}
			c.info = Info{Width: int(binary.BigEndian.Uint32(data)), Height: int(binary.BigEndian.Uint32(data[4:]))}
			err = c.write(header, data)
			if err != nil {
				return err
			}
		case kind == "eXIf":
			if err := c.pngOrientation(size); err != nil {
				return err
			}
		case slices.Contains(pngChunks, kind):
			if err := c.write(header); err != nil {
				return err
			}
			if err := c.copy(size + 4); err != nil {
				return err
			}
			if kind == "IEND" {
				return nil
			}
		case kind[0]&0x20 == 0: // An unknown chunk that a viewer needs.
			return ErrInvalid
		default:
			if err := c.skip(size + 4); err != nil {
				return err
			}
		}
	}
}

func (c *cleaner) pngOrientation(size int64) error {
	orientation, err := c.readOrientation(size)
	if err != nil {
		return err
	}
	if err := c.skip(4); err != nil || orientation == 1 || c.orientation != 1 {
		return err
	}
	c.orientation = orientation
	return c.write(pngChunk("eXIf", orientationTIFF(orientation)))
}

// readOrientation consumes a block of size bytes. The orientation is near its start.
func (c *cleaner) readOrientation(size int64) (int, error) {
	head, err := c.read(int(min(size, 64<<10)))
	if err != nil {
		return 0, err
	}
	head = bytes.TrimPrefix(head, []byte("Exif\x00\x00"))
	return tiffOrientation(head), c.skip(size - min(size, 64<<10))
}

func (c *cleaner) gif() error {
	header, err := c.read(13)
	if err != nil {
		return err
	}
	c.info = Info{Width: int(binary.LittleEndian.Uint16(header[6:])), Height: int(binary.LittleEndian.Uint16(header[8:]))}
	if err := c.write(header); err != nil {
		return err
	}
	if err := c.gifColors(header[10]); err != nil {
		return err
	}
	for images := 0; ; {
		block, err := c.r.ReadByte()
		// Many writers forget the final byte.
		if errors.Is(err, io.EOF) && images > 0 {
			block, err = 0x3b, nil
		}
		if err != nil {
			return err
		}
		switch block {
		case 0x3b:
			return c.write([]byte{block})
		case 0x2c:
			images++
			descriptor, err := c.read(9)
			if err != nil {
				return err
			}
			if err := c.write([]byte{block}, descriptor); err != nil {
				return err
			}
			if err := c.gifColors(descriptor[8]); err != nil {
				return err
			}
			if err := c.copy(1); err != nil {
				return err
			}
			if err := c.gifBlocks(true); err != nil {
				return err
			}
		case 0x21:
			if err := c.gifExtension(); err != nil {
				return err
			}
		default:
			return ErrInvalid
		}
	}
}

func (c *cleaner) gifColors(flags byte) error {
	if flags&0x80 == 0 {
		return nil
	}
	return c.copy(3 << (flags&7 + 1))
}

// gifExtension keeps frame timing and the repeat count of an animation.
func (c *cleaner) gifExtension() error {
	label, err := c.r.ReadByte()
	if err != nil {
		return err
	}
	keep := label == 0xf9
	if label == 0xff {
		head, err := c.r.Peek(12)
		if err != nil {
			return err
		}
		keep = head[0] == 11 && (string(head[1:]) == "NETSCAPE2.0" || string(head[1:]) == "ANIMEXTS1.0")
	}
	if keep {
		if err := c.write([]byte{0x21, label}); err != nil {
			return err
		}
	}
	return c.gifBlocks(keep)
}

func (c *cleaner) gifBlocks(keep bool) error {
	for {
		size, err := c.r.ReadByte()
		if err != nil {
			return err
		}
		if keep {
			if err := c.w.WriteByte(size); err != nil {
				return err
			}
			err = c.copy(int64(size))
		} else {
			err = c.skip(int64(size))
		}
		if err != nil || size == 0 {
			return err
		}
	}
}

// webp keeps the file length, because the length comes first and the personal data
// last. It overwrites that data with zeros in a chunk that viewers ignore.
func (c *cleaner) webp() error {
	header, err := c.read(12)
	if err != nil {
		return err
	}
	if err := c.write(header); err != nil {
		return err
	}
	for left := int64(binary.LittleEndian.Uint32(header[4:])) - 4; left > 0; {
		chunk, err := c.read(8)
		if err != nil {
			return err
		}
		size := int64(binary.LittleEndian.Uint32(chunk[4:]))
		padded := size + size&1
		if left -= 8 + padded; left < 0 {
			return ErrInvalid
		}
		switch kind := string(chunk[:4]); kind {
		case "VP8X", "VP8 ", "VP8L":
			if err := c.webpHeader(kind, chunk, size); err != nil {
				return err
			}
			if err := c.copy(padded - min(size, 10)); err != nil {
				return err
			}
		case "ICCP", "ANIM", "ANMF", "ALPH":
			if err := c.write(chunk); err != nil {
				return err
			}
			if err := c.copy(padded); err != nil {
				return err
			}
		case "EXIF":
			orientation, err := c.readOrientation(size)
			if err != nil {
				return err
			}
			if err := c.skip(padded - size); err != nil {
				return err
			}
			data := orientationTIFF(orientation)
			if int64(len(data)) > size {
				data = nil
			} else {
				c.orientation = orientation
			}
			if err := c.write(chunk, data); err != nil {
				return err
			}
			if err := c.zeros(padded - int64(len(data))); err != nil {
				return err
			}
		default:
			copy(chunk, "JUNK")
			if err := c.skip(padded); err != nil {
				return err
			}
			if err := c.write(chunk); err != nil {
				return err
			}
			if err := c.zeros(padded); err != nil {
				return err
			}
		}
	}
	if c.info == (Info{}) {
		return ErrInvalid
	}
	return nil
}

// webpHeader copies up to 10 bytes of an image chunk and reads the image size.
func (c *cleaner) webpHeader(kind string, chunk []byte, size int64) error {
	if size < 5 || size < 10 && kind != "VP8L" {
		return ErrInvalid
	}
	data, err := c.read(int(min(size, 10)))
	if err != nil {
		return err
	}
	var info Info
	switch kind {
	case "VP8X":
		data[0] &^= 0x04 // There is no XMP chunk any more.
		info = Info{Width: 1 + uint24(data[4:]), Height: 1 + uint24(data[7:])}
	case "VP8 ":
		if !bytes.Equal(data[3:6], []byte{0x9d, 0x01, 0x2a}) {
			return ErrInvalid
		}
		info = Info{Width: int(binary.LittleEndian.Uint16(data[6:]) & 0x3fff), Height: int(binary.LittleEndian.Uint16(data[8:]) & 0x3fff)}
	case "VP8L":
		if data[0] != 0x2f {
			return ErrInvalid
		}
		bits := binary.LittleEndian.Uint32(data[1:])
		info = Info{Width: 1 + int(bits&0x3fff), Height: 1 + int(bits>>14&0x3fff)}
	}
	if c.info == (Info{}) {
		c.info = info
	}
	return c.write(chunk, data)
}

func (c *cleaner) zeros(n int64) error {
	var block [4096]byte
	for ; n > 0; n -= int64(len(block)) {
		if err := c.write(block[:min(n, int64(len(block)))]); err != nil {
			return err
		}
	}
	return nil
}

func uint24(b []byte) int { return int(b[0]) | int(b[1])<<8 | int(b[2])<<16 }
