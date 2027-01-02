class PageRenderTest {
    void rendersPage(String html) {
        String rendered = Parser.parse(html).toString();
        assertEquals("<html>\n" +
            " <head></head>\n" +
            " <body>\n" +
            "  <div>\n" +
            "   <section>One</section>\n" +
            "   <section>Two</section>\n" +
            "  </div>\n" +
            " </body>\n" +
            "</html>", rendered);
    }
}
