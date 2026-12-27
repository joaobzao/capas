package com.joaobzao.capas

import com.joaobzao.capas.capas.Capa
import com.joaobzao.capas.capas.CapasRepositoryImpl
import com.joaobzao.capas.capas.CapasResponse
import com.joaobzao.capas.network.Api
import com.joaobzao.capas.network.GitHubWorkflowResponse
import com.joaobzao.capas.network.NetworkResult
import com.russhwolf.settings.MapSettings
import com.russhwolf.settings.Settings
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.last
import kotlinx.coroutines.test.runTest
import kotlin.test.Test
import kotlin.test.assertEquals

private fun capas(vararg ids: String) = ids.map { Capa(id = it, nome = it, url = "https://x/$it") }

private class SectionsApi(var response: CapasResponse) : Api {
    override suspend fun fetchCapas(): Flow<NetworkResult<CapasResponse>> =
        flowOf(NetworkResult.Success(response))

    override suspend fun fetchWorkflowStatus(): Flow<NetworkResult<GitHubWorkflowResponse>> =
        flowOf(NetworkResult.Success(GitHubWorkflowResponse(emptyList())))
}

private fun repo(api: Api, settings: Settings = MapSettings()) =
    CapasRepositoryImpl(api, settings, breadcrumb = {})

/** Revistas e Internacional: chegam a quem já usa a app, e o que se remove não volta. */
class CapasRepositorySectionsTest {

    private fun response(
        international: List<Capa> = emptyList(),
        magazines: List<Capa> = emptyList()
    ) = CapasResponse(
        mainNewspapers = capas("publico"),
        sportNewspapers = capas("a-bola"),
        economyNewspapers = emptyList(),
        internationalNewspapers = international,
        magazines = magazines
    )

    private suspend fun CapasRepositoryImpl.fetch(): CapasResponse =
        (getCapas().last() as NetworkResult.Success).data!!

    private fun List<Capa>.ids() = map { it.id }

    // Estado guardado por uma versão anterior às Revistas.
    private fun existingUser() = MapSettings(
        "allowed_capas" to "publico,a-bola,el-pais",
        "regionais_initialized" to true,
        "internacional_initialized" to true,
        "all_sections_resynced_sapo" to true
    )

    @Test
    fun existingUser_getsMagazinesAfterUpdate() = runTest {
        val repo = repo(SectionsApi(response(magazines = capas("lux", "maria"))), existingUser())

        assertEquals(listOf("lux", "maria"), repo.fetch().magazines.ids())
    }

    @Test
    fun removedMagazine_staysRemoved_andCanBeRestored() = runTest {
        val settings = existingUser()
        val api = SectionsApi(response(magazines = capas("lux", "maria")))
        val repo = repo(api, settings)
        repo.fetch()
        repo.removeId("lux")

        // Também depois de reabrir a app.
        val reopened = repo(api, settings)
        assertEquals(listOf("maria"), reopened.fetch().magazines.ids())
        assertEquals(listOf("lux"), reopened.getRemovedCapas().ids())

        reopened.restoreId("lux")
        assertEquals(listOf("maria", "lux"), reopened.fetch().magazines.ids())
    }

    @Test
    fun removedInternationalCover_staysRemoved() = runTest {
        val repo = repo(
            SectionsApi(response(international = capas("el-pais", "daily-mail"))), existingUser()
        )
        repo.fetch()
        repo.removeId("el-pais")

        assertEquals(listOf("daily-mail"), repo.fetch().internationalNewspapers.ids())
    }

    // As fontes são best-effort: um título em falta no primeiro dia tem de
    // aparecer quando voltar, também em instalações novas.
    @Test
    fun titleMissingOnFirstRun_appearsLater() = runTest {
        val api = SectionsApi(response(international = capas("daily-mail")))
        val repo = repo(api, MapSettings())
        repo.fetch()

        api.response = response(international = capas("daily-mail", "el-pais"), magazines = capas("lux"))
        val later = repo.fetch()

        assertEquals(listOf("daily-mail", "el-pais"), later.internationalNewspapers.ids())
        assertEquals(listOf("lux"), later.magazines.ids())
    }

    @Test
    fun freshInstall_removedMagazineStaysRemoved_andFavoritesIncludeMagazines() = runTest {
        val repo = repo(SectionsApi(response(magazines = capas("lux", "maria"))), MapSettings())
        repo.fetch()
        repo.removeId("lux")
        repo.toggleFavorite("maria")

        assertEquals(listOf("maria"), repo.fetch().magazines.ids())
        assertEquals(listOf("maria"), repo.getFavoriteCapas().ids())
    }
}
