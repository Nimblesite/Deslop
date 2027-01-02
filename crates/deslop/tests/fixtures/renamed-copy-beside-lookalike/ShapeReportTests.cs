namespace Reports.Tests
{
    public class ShapeReportTests
    {
        [Test]
        public void WritesCircleWithDefaults()
        {
            string text = ReportWriter.Render(new Circle(), typeof(object), Layout.Indented, new RenderSettings
            {
                TypeNames = TypeNames.Auto
            });

            TextAssert.AreEqual(@"{
  ""kind"": ""Reports.Shapes.Circle"",
  ""radius"": 0.0,
  ""label"": null,
  ""created"": ""0001-01-01T00:00:00""
}", text);
        }

        [Test]
        public void WritesCircleWithDefaultsThroughGenericEntry()
        {
            string text = ReportWriter.Render(new Circle(), typeof(object), Layout.Indented, new RenderSettings
            {
                TypeNames = TypeNames.Auto
            });

            TextAssert.AreEqual(@"{
  ""kind"": ""Reports.Shapes.Circle"",
  ""radius"": 0.0,
  ""label"": null,
  ""created"": ""0001-01-01T00:00:00""
}", text);
        }
    }
}
