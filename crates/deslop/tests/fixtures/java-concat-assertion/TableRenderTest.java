class TableRenderTest {
    void rendersTable(Document doc) {
        String out = doc.body().html();
        assertEquals("<table>\n" +
            " <tbody>\n" +
            "  <tr>\n" +
            "   <td>\n" +
            "    <p>Alpha</p>\n" +
            "    <p>Beta</p>\n" +
            "   </td>\n" +
            "  </tr>\n" +
            " </tbody>\n" +
            "</table>", out);
    }
}
