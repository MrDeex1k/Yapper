package yapper

import java.text.Normalizer

internal actual fun pollNfc(text: String): String = Normalizer.normalize(text, Normalizer.Form.NFC)
