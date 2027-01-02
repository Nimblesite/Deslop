class SecondTableTest {
    void verifiesTable(Document document) {
        String html = document.body().html();
        assertEquals("<table>\n" +
            " <tbody>\n" +
            "  <tr>\n" +
            "   <td>\n" +
            "    <p>Alpha</p>\n" +
            "    <p>Beta</p>\n" +
            "   </td>\n" +
            "  </tr>\n" +
            " </tbody>\n" +
            "</table>", html);
    }
}
