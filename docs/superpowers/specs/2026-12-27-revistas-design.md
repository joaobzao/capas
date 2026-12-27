# Secção Revistas

**Objetivo:** mostrar na app todas as revistas que o SAPO lista (~100), numa secção própria.

**Abordagem:** sexta secção, como o Internacional. Alternativa rejeitada: juntar as
revistas aos Jornais Nacionais — dispensava uma release, mas enterrava os jornais.

**Decisões**
- Separador "Revistas" (EN "Magazines") em último, com o comportamento dos restantes.
- Todos os títulos, sem filtro de antiguidade; edição mais recente primeiro.
- O vercapas substitui o SAPO quando é mais recente.
- Cada título numa só secção: Viajar e Teste Saúde ficam em Economia; Visão, Sábado
  e Selecções ficam nos Jornais Nacionais.
- Se a página das revistas falhar, os jornais são publicados na mesma.
- A app regista os ids já oferecidos (Internacional e Revistas): títulos novos
  aparecem, os removidos não voltam. Corrige o Internacional, que voltava sempre.
- Sem anúncio "novidades".

**Lançamento:** scraper primeiro (as versões atuais ignoram secções desconhecidas);
o separador chega com as releases de Android e iOS.
