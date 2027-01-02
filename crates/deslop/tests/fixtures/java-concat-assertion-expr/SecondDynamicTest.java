class SecondDynamicTest {
    void verifiesBanner(Document document, String label) {
        String rendered = document.body().html();
        assertEquals("<article>\n" +
            " <section>\n" +
            "  <header>\n" +
            "   <h1>" + label + "</h1>\n" +
            "  </header>\n" +
            " </section>\n" +
            "</article>", rendered);
    }
}
