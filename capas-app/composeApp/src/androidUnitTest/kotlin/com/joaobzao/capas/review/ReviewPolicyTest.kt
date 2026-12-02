package com.joaobzao.capas.review

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class ReviewPolicyTest {

    private val day0 = 20_000L

    /** Utilizador que abriu a app nos dias indicados (relativos a day0). */
    private fun usedOn(vararg days: Int): ReviewState =
        days.fold(ReviewState()) { s, d -> ReviewPolicy.recordUsage(s, day0 + d) }

    @Test
    fun variasAberturasNoMesmoDiaContamUmaVez() {
        assertEquals(1, usedOn(0, 0, 0).usageDays)
        assertEquals(3, usedOn(0, 0, 1, 1, 5).usageDays)
    }

    @Test
    fun naoPedeANovoUtilizador() {
        assertFalse(ReviewPolicy.shouldAsk(usedOn(0), day0))
        assertFalse(ReviewPolicy.shouldAsk(ReviewState(), day0))
    }

    @Test
    fun naoPedeSemDiasDeUsoSuficientes() {
        // 10 dias desde a instalação, mas só 3 dias de uso.
        assertFalse(ReviewPolicy.shouldAsk(usedOn(0, 4, 10), day0 + 10))
    }

    @Test
    fun pedeAUtilizadorRegular() {
        assertTrue(ReviewPolicy.shouldAsk(usedOn(0, 1, 2, 3), day0 + 3))
    }

    @Test
    fun naoVoltaAPedirAntesDoIntervalo() {
        val asked = ReviewPolicy.markAsked(usedOn(0, 1, 2, 3), day0 + 3)
        assertFalse(ReviewPolicy.shouldAsk(asked, day0 + 3))
        assertFalse(ReviewPolicy.shouldAsk(asked, day0 + 3 + ReviewPolicy.REASK_AFTER_DAYS - 1))
        assertTrue(ReviewPolicy.shouldAsk(asked, day0 + 3 + ReviewPolicy.REASK_AFTER_DAYS))
    }
}
