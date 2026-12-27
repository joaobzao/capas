package com.joaobzao.capas.review

import android.app.Activity
import android.content.Context
import androidx.core.content.edit
import com.google.android.play.core.review.ReviewManagerFactory
import com.joaobzao.capas.analytics.CapasAnalytics
import com.joaobzao.capas.logBreadcrumb
import java.time.LocalDate

/**
 * Liga a [ReviewPolicy] à Play In-App Review API, guardando o estado em
 * SharedPreferences. A Play Store decide se mostra o cartão (quota, conta,
 * instalação fora da Play) e nunca nos diz se o utilizador avaliou.
 */
object ReviewPrompter {
    private const val PREFS = "review_prompt"
    private const val KEY_LAST_USAGE = "last_usage_day"
    private const val KEY_USAGE_DAYS = "usage_days"
    private const val KEY_LAST_ASKED = "last_asked_day"

    private fun today() = LocalDate.now().toEpochDay()

    /** Chamar quando a app vem para primeiro plano. */
    fun recordUsage(context: Context) {
        save(context, ReviewPolicy.recordUsage(load(context), today()))
    }

    /** Chamar num momento positivo (ex.: depois de ler uma capa). */
    fun maybeAsk(activity: Activity) {
        val state = load(activity)
        val today = today()
        if (!ReviewPolicy.shouldAsk(state, today)) return

        // Marcar já, para não repetir o pedido enquanto o fluxo assíncrono corre.
        save(activity, ReviewPolicy.markAsked(state, today))
        CapasAnalytics.trackReviewPromptRequested(state.usageDays)
        logBreadcrumb("review: requesting in-app review")

        val manager = ReviewManagerFactory.create(activity)
        manager.requestReviewFlow().addOnCompleteListener { request ->
            if (request.isSuccessful && !activity.isFinishing && !activity.isDestroyed) {
                manager.launchReviewFlow(activity, request.result)
            } else {
                logBreadcrumb("review: request failed (${request.exception?.message})")
            }
        }
    }

    private fun load(context: Context): ReviewState {
        val p = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        return ReviewState(
            lastUsageDay = p.getLong(KEY_LAST_USAGE, ReviewState.NEVER),
            usageDays = p.getInt(KEY_USAGE_DAYS, 0),
            lastAskedDay = p.getLong(KEY_LAST_ASKED, ReviewState.NEVER),
        )
    }

    private fun save(context: Context, state: ReviewState) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit {
            putLong(KEY_LAST_USAGE, state.lastUsageDay)
            putInt(KEY_USAGE_DAYS, state.usageDays)
            putLong(KEY_LAST_ASKED, state.lastAskedDay)
        }
    }
}
