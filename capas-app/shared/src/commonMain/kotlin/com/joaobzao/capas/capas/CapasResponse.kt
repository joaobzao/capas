package com.joaobzao.capas.capas

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
data class CapasResponse(
    @SerialName("Jornais Nacionais")
    val mainNewspapers: List<Capa>,
    @SerialName("Desporto")
    val sportNewspapers: List<Capa>,
    @SerialName("Economia e Gestão")
    val economyNewspapers: List<Capa>,
    @SerialName("Regionais")
    val regionalNewspapers: List<Capa> = emptyList(),
    @SerialName("Internacional")
    val internationalNewspapers: List<Capa> = emptyList(),
    @SerialName("Revistas")
    val magazines: List<Capa> = emptyList()
) {
    /** Todas as capas, pela ordem das secções na app. */
    fun allCapas(): List<Capa> = mainNewspapers + sportNewspapers + economyNewspapers +
            regionalNewspapers + internationalNewspapers + magazines
}

@Serializable
data class Capa(
    val id: String,
    val nome: String,
    val url: String,
    val lastUpdated: String? = null
)