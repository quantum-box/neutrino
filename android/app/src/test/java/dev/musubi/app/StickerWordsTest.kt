package dev.musubi.app

import org.junit.Assert.assertEquals
import org.junit.Test

/** What stands on a sticker is told apart from what is to be drawn. */
class StickerWordsTest {
    @Test fun wordsAreTakenOut() {
        for ((wish, words, rest) in listOf(
            Triple("もっと笑顔にして", null, "もっと笑顔にして"),
            Triple("「ねむい」にして", "ねむい", ""),
            Triple("「ねむい」", "ねむい", ""),
            Triple("文字は「おつかれさま！」でお願いします", "おつかれさま！", ""),
            Triple("「ねむい」って入れてください。", "ねむい", ""),
            Triple("帽子をかぶせて、「おはよう」と入れて", "おはよう", "帽子をかぶせて"),
            Triple("「ありがとう」の文字を入れて、花を持たせて", "ありがとう", "花を持たせて"),
            Triple("文字を消して", "", ""),
            Triple("文字なしで", "", ""),
            Triple("「トトロ」みたいな森の生き物", null, "「トトロ」みたいな森の生き物"),
        )) assertEquals(wish, words to rest, wordsIn(wish))
    }
}
