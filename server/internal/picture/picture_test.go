package picture

import (
	"bytes"
	"encoding/binary"
	"errors"
	"image"
	"image/color"
	"image/gif"
	"image/jpeg"
	"image/png"
	"io"
	"slices"
	"testing"
	"testing/iotest"
)

// private marks everything that must not leave the server.
const private = "PRIVATE-DATA"

func sample() *image.NRGBA {
	img := image.NewNRGBA(image.Rect(0, 0, 40, 24))
	for y := range 24 {
		for x := range 40 {
			img.Set(x, y, color.NRGBA{uint8(x * 6), uint8(y * 10), uint8(x * y), 255})
		}
	}
	return img
}

func encoded(t *testing.T, encode func(io.Writer) error) []byte {
	t.Helper()
	var b bytes.Buffer
	if err := encode(&b); err != nil {
		t.Fatal(err)
	}
	return b.Bytes()
}

func jpegFile(t *testing.T) []byte {
	return encoded(t, func(w io.Writer) error { return jpeg.Encode(w, sample(), nil) })
}

func pngFile(t *testing.T) []byte {
	return encoded(t, func(w io.Writer) error { return png.Encode(w, sample()) })
}

func gifFile(t *testing.T) []byte {
	palette := color.Palette{color.Black, color.White}
	frame := image.NewPaletted(image.Rect(0, 0, 40, 24), palette)
	frame.SetColorIndex(3, 3, 1)
	second := image.NewPaletted(frame.Rect, palette)
	return encoded(t, func(w io.Writer) error {
		return gif.EncodeAll(w, &gif.GIF{Image: []*image.Paletted{frame, second}, Delay: []int{7, 9}, LoopCount: 5})
	})
}

func segment(marker byte, data string) []byte {
	return slices.Concat([]byte{0xff, marker}, binary.BigEndian.AppendUint16(nil, uint16(len(data)+2)), []byte(data))
}

func riff(chunks ...[]byte) []byte {
	body := slices.Concat(chunks...)
	return slices.Concat([]byte("RIFF"), binary.LittleEndian.AppendUint32(nil, uint32(len(body)+4)), []byte("WEBP"), body)
}

func webpChunk(kind string, data []byte) []byte {
	chunk := slices.Concat([]byte(kind), binary.LittleEndian.AppendUint32(nil, uint32(len(data))), data)
	if len(data)%2 == 1 {
		chunk = append(chunk, 0)
	}
	return chunk
}

// photoTIFF is little endian EXIF data with an orientation and a private value.
func photoTIFF(orientation byte) string {
	return "II*\x00\x08\x00\x00\x00\x02\x00" +
		"\x0f\x01\x02\x00\x0c\x00\x00\x00\x26\x00\x00\x00" +
		"\x12\x01\x03\x00\x01\x00\x00\x00" + string([]byte{orientation}) + "\x00\x00\x00" +
		"\x00\x00\x00\x00" + private
}

func clean(t *testing.T, file []byte) ([]byte, Info) {
	t.Helper()
	var out bytes.Buffer
	// Short reads must not change the result.
	info, err := Clean(&out, iotest.HalfReader(bytes.NewReader(file)), Detect(file))
	if err != nil {
		t.Fatal(err)
	}
	if bytes.Contains(out.Bytes(), []byte(private)) {
		t.Error("personal data survived")
	}
	return out.Bytes(), info
}

func samePixels(t *testing.T, before, after []byte) {
	t.Helper()
	a, _, err := image.Decode(bytes.NewReader(before))
	if err != nil {
		t.Fatal(err)
	}
	b, _, err := image.Decode(bytes.NewReader(after))
	if err != nil {
		t.Fatal(err)
	}
	for y := range a.Bounds().Dy() {
		for x := range a.Bounds().Dx() {
			if a.At(x, y) != b.At(x, y) {
				t.Fatalf("pixel %d,%d changed", x, y)
			}
		}
	}
}

func TestDetect(t *testing.T) {
	for want, file := range map[string][]byte{
		JPEG: jpegFile(t), PNG: pngFile(t), GIF: gifFile(t), WebP: riff(), "": []byte("RIFF....WAVE"),
	} {
		if got := Detect(file[:SniffLength]); got != want {
			t.Errorf("Detect = %q, want %q", got, want)
		}
	}
	if Detect(nil) != "" || Detect([]byte("RIFF")) != "" || Detect([]byte("<svg xmlns")) != "" {
		t.Error("short or unsupported data detected as an image")
	}
}

func TestCleanJPEG(t *testing.T) {
	original := jpegFile(t)
	jfif := segment(0xe0, "JFIF\x00\x01\x02\x00\x00\x01\x00\x01\x00\x00")
	icc, adobe := segment(0xe2, "ICC_PROFILE\x00\x01\x01profile"), segment(0xee, "Adobe\x00\x64\x00\x00\x00\x00\x00")
	file := slices.Concat(original[:2],
		jfif, segment(0xe0, "JFXX\x00"+private),
		segment(0xe1, "Exif\x00\x00"+photoTIFF(6)), segment(0xe1, "http://ns.adobe.com/xap/1.0/\x00"+private),
		icc, segment(0xe2, "MPF\x00"+private), segment(0xed, "Photoshop 3.0\x00"+private), adobe,
		segment(0xfe, private), original[2:], []byte(private), original)
	cleaned, info := clean(t, file)
	if info != (Info{24, 40}) {
		t.Errorf("info = %v, want the turned size", info)
	}
	samePixels(t, slices.Concat(original[:2], jfif, adobe, original[2:]), cleaned)
	if !bytes.Contains(cleaned, icc) || !bytes.Contains(cleaned, adobe) || !bytes.Contains(cleaned, jfif) {
		t.Error("color information removed")
	}
	at := bytes.Index(cleaned, []byte("Exif\x00\x00"))
	if at < 0 || tiffOrientation(cleaned[at+6:]) != 6 {
		t.Error("orientation lost")
	}
	if !bytes.HasSuffix(cleaned, []byte{0xff, 0xd9}) || bytes.Count(cleaned, []byte{0xff, 0xd8, 0xff}) != 1 {
		t.Error("data after the image survived")
	}
	again, _ := clean(t, cleaned)
	if !bytes.Equal(again, cleaned) {
		t.Error("cleaning a clean image changed it")
	}

	upright, info := clean(t, slices.Concat(original[:2], segment(0xe1, "Exif\x00\x00"+photoTIFF(1)), original[2:]))
	if info != (Info{40, 24}) || !bytes.Equal(upright, original) {
		t.Error("an upright image kept EXIF data")
	}
}

func TestCleanPNG(t *testing.T) {
	original := pngFile(t)
	header := 8 + 25
	gamma := pngChunk("gAMA", []byte{0, 0, 0xb1, 0x8f})
	file := slices.Concat(original[:header], gamma, pngChunk("eXIf", []byte(photoTIFF(8))),
		pngChunk("tEXt", []byte("Author\x00"+private)), pngChunk("iTXt", []byte(private)), pngChunk("tIME", make([]byte, 7)),
		pngChunk("prVt", []byte(private)), original[header:], []byte(private))
	cleaned, info := clean(t, file)
	if info != (Info{24, 40}) {
		t.Errorf("info = %v, want the turned size", info)
	}
	samePixels(t, original, cleaned)
	want := slices.Concat(original[:header], gamma, pngChunk("eXIf", orientationTIFF(8)), original[header:])
	if !bytes.Equal(cleaned, want) {
		t.Error("unexpected chunks")
	}
}

func TestCleanGIF(t *testing.T) {
	original := gifFile(t)
	trailer := len(original) - 1
	extension := func(label byte, app string) []byte {
		data := []byte{0x21, label}
		if app != "" {
			data = append(append(data, byte(len(app))), app...)
		}
		return append(append(append(data, byte(len(private))), private...), 0)
	}
	file := slices.Concat(original[:trailer], extension(0xfe, ""), extension(0xff, "XMP DataXMP"), original[trailer:], []byte(private))
	cleaned, info := clean(t, file)
	if info != (Info{40, 24}) || !bytes.Equal(cleaned, original) {
		t.Error("the image changed")
	}
	animation, err := gif.DecodeAll(bytes.NewReader(cleaned))
	if err != nil {
		t.Fatal(err)
	}
	if len(animation.Image) != 2 || animation.LoopCount != 5 || !slices.Equal(animation.Delay, []int{7, 9}) {
		t.Error("the animation changed")
	}
	if untrailed, _ := clean(t, original[:trailer]); !bytes.Equal(untrailed, original) {
		t.Error("missing trailer not repaired")
	}
}

func TestCleanWebP(t *testing.T) {
	// 0x2f, then 14 bits each of width-1 and height-1.
	bits := binary.LittleEndian.AppendUint32([]byte{0x2f}, 39|23<<14)
	lossless := webpChunk("VP8L", append(bits, "pixel data"...))
	extended := webpChunk("VP8X", []byte{0x2c, 0, 0, 0, 39, 0, 0, 23, 0, 0})
	icc := webpChunk("ICCP", []byte("profile"))
	exif := webpChunk("EXIF", []byte("Exif\x00\x00"+photoTIFF(6)))
	file := slices.Concat(riff(extended, icc, lossless, exif, webpChunk("XMP ", []byte(private+"!")), webpChunk("ABCD", []byte(private))), []byte(private))
	cleaned, info := clean(t, file)
	if info != (Info{24, 40}) {
		t.Errorf("info = %v, want the turned size", info)
	}
	if len(cleaned) != len(file)-len(private) || int(binary.LittleEndian.Uint32(cleaned[4:])) != len(cleaned)-8 {
		t.Error("the length does not match the header")
	}
	if !bytes.Contains(cleaned, lossless) || !bytes.Contains(cleaned, icc) {
		t.Error("the picture changed")
	}
	if cleaned[20] != 0x28 {
		t.Errorf("flags = %#x: XMP must be cleared, EXIF and ICC kept", cleaned[20])
	}
	at := bytes.Index(cleaned, []byte("EXIF")) + 8
	if tiffOrientation(cleaned[at:]) != 6 {
		t.Error("orientation lost")
	}

	if _, info := clean(t, riff(lossless)); info != (Info{40, 24}) {
		t.Errorf("lossless info = %v", info)
	}
	lossy := webpChunk("VP8 ", []byte{0, 0, 0, 0x9d, 0x01, 0x2a, 40, 0, 24, 0, 1, 2, 3})
	if _, info := clean(t, riff(lossy)); info != (Info{40, 24}) {
		t.Errorf("lossy info = %v", info)
	}
}

func TestCleanRejectsDamagedImages(t *testing.T) {
	jpegData, pngData, gifData := jpegFile(t), pngFile(t), gifFile(t)
	webpData := riff(webpChunk("VP8L", binary.LittleEndian.AppendUint32([]byte{0x2f}, 39|23<<14)))
	for _, tt := range []struct {
		name, format string
		file         []byte
	}{
		{"empty", JPEG, nil},
		{"unknown format", "image/bmp", []byte("BM")},
		{"JPEG without an end", JPEG, jpegData[:len(jpegData)-2]},
		{"JPEG without a frame", JPEG, []byte{0xff, 0xd8, 0xff, 0xd9}},
		{"JPEG with a short segment", JPEG, []byte{0xff, 0xd8, 0xff, 0xe1, 0, 1}},
		{"JPEG with data between segments", JPEG, slices.Concat(jpegData[:2], []byte(private), jpegData[2:])},
		{"PNG without an end", PNG, pngData[:len(pngData)-12]},
		{"PNG with a huge chunk", PNG, slices.Concat(pngData[:33], []byte("\xff\xff\xff\xfftEXt"))},
		{"PNG with an unknown critical chunk", PNG, slices.Concat(pngData[:33], pngChunk("ABCD", nil), pngData[33:])},
		{"PNG without a header", PNG, slices.Concat(pngData[:8], pngData[33:])},
		{"GIF with an unknown block", GIF, slices.Concat(gifData[:len(gifData)-1], []byte{0x55})},
		{"GIF without images", GIF, gifData[:13]},
		{"WebP shorter than its header", WebP, webpData[:len(webpData)-2]},
		{"WebP with a chunk past the end", WebP, riff([]byte("VP8L\xff\x00\x00\x00/"))},
		{"WebP without an image", WebP, riff()},
	} {
		t.Run(tt.name, func(t *testing.T) {
			if info, err := Clean(io.Discard, bytes.NewReader(tt.file), tt.format); !errors.Is(err, ErrInvalid) || info != (Info{}) {
				t.Errorf("Clean = %v, %v", info, err)
			}
		})
	}
}

func TestCleanReportsOtherErrors(t *testing.T) {
	broken := errors.New("connection lost")
	source := io.MultiReader(bytes.NewReader(jpegFile(t)[:100]), iotest.ErrReader(broken))
	if _, err := Clean(io.Discard, source, JPEG); !errors.Is(err, broken) || errors.Is(err, ErrInvalid) {
		t.Errorf("err = %v", err)
	}
}

func FuzzClean(f *testing.F) {
	for _, head := range []string{"\xff\xd8\xff\xe1\x00\x08Exif\x00\x00\xff\xd9", pngSignature, "GIF89a", "RIFF\x20\x00\x00\x00WEBPEXIF"} {
		f.Add([]byte(head))
	}
	f.Fuzz(func(t *testing.T, data []byte) {
		var out bytes.Buffer
		if _, err := Clean(&out, bytes.NewReader(data), Detect(data)); err == nil && out.Len() > len(data)+16 {
			t.Errorf("%d bytes grew to %d", len(data), out.Len())
		}
	})
}
