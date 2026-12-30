package dev.musubi.app

/** The Rust library that the Apple apps and the server use too. JSON goes in and comes out, as UTF-8. */
object Native {
    init { System.loadLibrary("native") }

    /** Asked in the middle of [talk], on its thread. */
    fun interface Wire { fun call(request: ByteArray): ByteArray }

    @JvmStatic external fun keys(request: ByteArray): ByteArray?
    @JvmStatic external fun vault(request: ByteArray): ByteArray?
    /** Waits for the server, so never on the main thread. */
    @JvmStatic external fun talk(request: ByteArray, wire: Wire): ByteArray?
}
