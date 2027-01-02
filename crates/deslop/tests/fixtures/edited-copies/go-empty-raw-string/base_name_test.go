package path

func TestBaseName(t *testing.T) {
	for _, test := range []struct {
		path   any
		expect any
	}{
		{filepath.FromSlash(`foo/bar.txt`), `bar`},
		{filepath.FromSlash(`foo/bar/txt `), `txt `},
		{filepath.FromSlash(`foo/bar.t`), `bar`},
		{`foo.bar.txt`, `foo.bar`},
		{`.x`, ``},
		{``, `.`},
		{tstNoStringer{}, false},
	} {
		result, err := ns.BaseName(test.path)
		c.Assert(err, qt.IsNil)
		c.Assert(result, qt.Equals, test.expect)
	}
}
