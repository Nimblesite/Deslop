namespace Reports.Tests
{
    public class FilterModelTests
    {
        [Test]
        public void LeavesStaticFieldsOut()
        {
            string text = ReportWriter.Render(new FilterModel(), Layout.Indented, new RenderSettings
            {
                Resolver = new FieldResolver
                {
                    IgnoreMarked = false
                }
            });

            TextAssert.AreEqual(@"{
  ""active"": false,
  ""confirmed"": false,
  ""needsAction"": false,
  ""needsAdvice"": false
}", text);
        }
    }
}
