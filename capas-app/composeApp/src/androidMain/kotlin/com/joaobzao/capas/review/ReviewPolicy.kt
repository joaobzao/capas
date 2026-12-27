package com.joaobzao.capas.review

/**
 * Estado persistido para decidir quando pedir uma avaliação na Play Store.
 * Os dias são epoch days (LocalDate.toEpochDay()); NEVER significa "nunca".
 */
data class ReviewState(
    val lastUsageDay: Long = NEVER,
    val usageDays: Int = 0,
    val lastAskedDay: Long = NEVER,
) {
    companion object {
        const val NEVER = -1L
    }
}

/**
 * Regra pura (sem Android) para o pedido de avaliação: só pedimos a quem já
 * usa a app com regularidade e nunca mais do que uma vez a cada
 * [REASK_AFTER_DAYS]. A própria Play Store aplica ainda a sua quota e pode
 * decidir não mostrar nada.
 */
object ReviewPolicy {
    /** Dias distintos em que a app foi aberta (implica ≥ 3 dias desde a 1.ª vez). */
    const val MIN_USAGE_DAYS = 4
    const val REASK_AFTER_DAYS = 120

    fun recordUsage(state: ReviewState, today: Long): ReviewState =
        if (state.lastUsageDay == today) state
        else state.copy(lastUsageDay = today, usageDays = state.usageDays + 1)

    fun shouldAsk(state: ReviewState, today: Long): Boolean {
        if (state.usageDays < MIN_USAGE_DAYS) return false
        return state.lastAskedDay == ReviewState.NEVER ||
            today - state.lastAskedDay >= REASK_AFTER_DAYS
    }

    fun markAsked(state: ReviewState, today: Long): ReviewState =
        state.copy(lastAskedDay = today)
}
