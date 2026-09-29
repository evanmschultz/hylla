// A file-scoped namespace: the form `dotnet new` templates write, and one a
// compilation unit cannot combine with a block namespace.
namespace Sample.Reports;

public static class Report
{
    public static string Describe(int side) => "area=" + side * side;
}
