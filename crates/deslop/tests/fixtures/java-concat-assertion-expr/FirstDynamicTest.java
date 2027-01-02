class FirstDynamicTest {
    void rendersBanner(Document doc, String heading) {
        String out = doc.body().html();
        assertEquals("<table>\n" +
            " <tbody>\n" +
            "  <tr>\n" +
            "   <td>" + heading + "</td>\n" +
            "  </tr>\n" +
            " </tbody>\n" +
            "</table>", out);
    }
}
