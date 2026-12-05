using System.Collections.Generic;
using System.Collections.Immutable;
using System.Linq;
using System.Text;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Text;

namespace WasmGameQueue.Protocol.Generators;

/// <summary>
/// Emits <c>FromStructuredValue</c> decoders for <c>partial</c> types marked with
/// <c>[WasmGameQueue.Protocol.StructuredValueRecord]</c>, reading each constructor parameter from the
/// mapping field named after it in <c>snake_case</c> (or <c>[StructuredField("key")]</c>).
/// </summary>
[Generator(LanguageNames.CSharp)]
public sealed class StructuredValueRecordGenerator : IIncrementalGenerator
{
    private const string RecordAttribute = "WasmGameQueue.Protocol.StructuredValueRecordAttribute";
    private const string FieldAttribute = "WasmGameQueue.Protocol.StructuredFieldAttribute";

    private static readonly DiagnosticDescriptor NotPartial = new(
        "WGQ001",
        "StructuredValueRecord type must be partial",
        "Type '{0}' is marked [StructuredValueRecord] but is not declared partial",
        "WasmGameQueue.Generators",
        DiagnosticSeverity.Error,
        isEnabledByDefault: true);

    private static readonly DiagnosticDescriptor UnsupportedType = new(
        "WGQ002",
        "Unsupported StructuredValueRecord member type",
        "Parameter '{0}' of '{1}' has type '{2}', which cannot be decoded from a StructuredValue",
        "WasmGameQueue.Generators",
        DiagnosticSeverity.Error,
        isEnabledByDefault: true);

    private static readonly DiagnosticDescriptor NoConstructor = new(
        "WGQ003",
        "StructuredValueRecord type needs a constructor",
        "Type '{0}' has no public constructor with parameters to decode into",
        "WasmGameQueue.Generators",
        DiagnosticSeverity.Error,
        isEnabledByDefault: true);

    public void Initialize(IncrementalGeneratorInitializationContext context)
    {
        IncrementalValuesProvider<RecordModel> models = context.SyntaxProvider.ForAttributeWithMetadataName(
            RecordAttribute,
            static (node, _) => node is TypeDeclarationSyntax,
            static (ctx, _) => BuildModel((INamedTypeSymbol)ctx.TargetSymbol, (TypeDeclarationSyntax)ctx.TargetNode));

        context.RegisterSourceOutput(models, static (spc, model) =>
        {
            foreach (Diagnostic diagnostic in model.Diagnostics)
            {
                spc.ReportDiagnostic(diagnostic);
            }

            if (model.Source is not null)
            {
                spc.AddSource(model.HintName, SourceText.From(model.Source, Encoding.UTF8));
            }
        });
    }

    private sealed class RecordModel
    {
        public string HintName = "";
        public string? Source;
        public ImmutableArray<Diagnostic> Diagnostics = ImmutableArray<Diagnostic>.Empty;
    }

    private static RecordModel BuildModel(INamedTypeSymbol type, TypeDeclarationSyntax syntax)
    {
        var model = new RecordModel
        {
            HintName = type.ToDisplayString(SymbolDisplayFormat.FullyQualifiedFormat)
                .Replace("global::", "").Replace('<', '_').Replace('>', '_') + ".StructuredValue.g.cs",
        };
        var diagnostics = ImmutableArray.CreateBuilder<Diagnostic>();
        Location location = syntax.Identifier.GetLocation();

        if (!syntax.Modifiers.Any(SyntaxKind.PartialKeyword))
        {
            diagnostics.Add(Diagnostic.Create(NotPartial, location, type.Name));
            model.Diagnostics = diagnostics.ToImmutable();
            return model;
        }

        IMethodSymbol? ctor = type.InstanceConstructors
            .Where(c => c.DeclaredAccessibility == Accessibility.Public && c.Parameters.Length > 0)
            .Where(c => !(c.Parameters.Length == 1 && SymbolEqualityComparer.Default.Equals(c.Parameters[0].Type, type)))
            .OrderByDescending(c => c.Parameters.Length)
            .FirstOrDefault();

        if (ctor is null)
        {
            diagnostics.Add(Diagnostic.Create(NoConstructor, location, type.Name));
            model.Diagnostics = diagnostics.ToImmutable();
            return model;
        }

        var args = new List<string>();
        foreach (IParameterSymbol parameter in ctor.Parameters)
        {
            string key = FieldKey(parameter, type);
            string? read = ReadExpression(parameter.Type, parameter.NullableAnnotation, key);
            if (read is null)
            {
                Location paramLocation = parameter.Locations.FirstOrDefault() ?? location;
                diagnostics.Add(Diagnostic.Create(
                    UnsupportedType, paramLocation, parameter.Name, type.Name, parameter.Type.ToDisplayString()));
                continue;
            }
            args.Add(read);
        }

        model.Diagnostics = diagnostics.ToImmutable();
        if (diagnostics.Count == 0)
        {
            model.Source = Emit(type, args);
        }
        return model;
    }

    private static string FieldKey(IParameterSymbol parameter, INamedTypeSymbol type)
    {
        string? explicitKey = ExplicitKey(parameter.GetAttributes());
        if (explicitKey is null)
        {
            // Primary-constructor records may carry the attribute on the generated property instead.
            IPropertySymbol? property = type.GetMembers(parameter.Name).OfType<IPropertySymbol>().FirstOrDefault();
            if (property is not null)
            {
                explicitKey = ExplicitKey(property.GetAttributes());
            }
        }
        return explicitKey ?? ToSnakeCase(parameter.Name);
    }

    private static string? ExplicitKey(ImmutableArray<AttributeData> attributes)
    {
        foreach (AttributeData attribute in attributes)
        {
            if (attribute.AttributeClass?.ToDisplayString() == FieldAttribute &&
                attribute.ConstructorArguments.Length == 1 &&
                attribute.ConstructorArguments[0].Value is string key)
            {
                return key;
            }
        }
        return null;
    }

    private static string? ReadExpression(ITypeSymbol type, NullableAnnotation nullability, string key)
    {
        string k = SymbolDisplay.FormatLiteral(key, quote: true);

        switch (type.SpecialType)
        {
            case SpecialType.System_Boolean: return $"reader.Bool({k})";
            case SpecialType.System_Int32: return $"reader.S32({k})";
            case SpecialType.System_Int64: return $"reader.S64({k})";
            case SpecialType.System_UInt32: return $"reader.U32({k})";
            case SpecialType.System_UInt64: return $"reader.U64({k})";
            case SpecialType.System_Double: return $"reader.F64({k})";
            case SpecialType.System_String:
                return nullability == NullableAnnotation.Annotated ? $"reader.Str({k})" : $"reader.StrOrEmpty({k})";
        }

        if (IsRecordType(type))
        {
            string name = type.WithNullableAnnotation(NullableAnnotation.NotAnnotated)
                .ToDisplayString(SymbolDisplayFormat.FullyQualifiedFormat);
            return nullability == NullableAnnotation.Annotated && type.IsReferenceType
                ? $"reader.NestedOrNull({k}, static c => {name}.FromStructuredValue(c))"
                : $"reader.Nested({k}, static c => {name}.FromStructuredValue(c))";
        }

        if (type is INamedTypeSymbol { IsGenericType: true } named &&
            named.TypeArguments.Length == 1 &&
            IsRecordType(named.TypeArguments[0]) &&
            named.ConstructedFrom.ToDisplayString() is
                "System.Collections.Generic.IReadOnlyList<T>" or
                "System.Collections.Generic.IReadOnlyCollection<T>" or
                "System.Collections.Generic.IEnumerable<T>")
        {
            string element = named.TypeArguments[0].ToDisplayString(SymbolDisplayFormat.FullyQualifiedFormat);
            return $"reader.Sequence({k}, static e => {element}.FromStructuredValue(e))";
        }

        return null;
    }

    private static bool IsRecordType(ITypeSymbol type) =>
        type.GetAttributes().Any(a => a.AttributeClass?.ToDisplayString() == RecordAttribute);

    private static string Emit(INamedTypeSymbol type, List<string> args)
    {
        var sb = new StringBuilder();
        sb.AppendLine("// <auto-generated by WasmGameQueue.Protocol.Generators />");
        sb.AppendLine("#nullable enable");
        sb.AppendLine();

        bool hasNamespace = !type.ContainingNamespace.IsGlobalNamespace;
        if (hasNamespace)
        {
            sb.Append("namespace ").Append(type.ContainingNamespace.ToDisplayString()).AppendLine(";");
            sb.AppendLine();
        }

        var containers = new Stack<INamedTypeSymbol>();
        for (INamedTypeSymbol? outer = type.ContainingType; outer is not null; outer = outer.ContainingType)
        {
            containers.Push(outer);
        }

        string indent = "";
        foreach (INamedTypeSymbol outer in containers)
        {
            sb.Append(indent).Append("partial ").Append(Keyword(outer)).Append(' ').AppendLine(outer.Name);
            sb.Append(indent).AppendLine("{");
            indent += "    ";
        }

        string self = type.ToDisplayString(SymbolDisplayFormat.FullyQualifiedFormat);
        sb.Append(indent).Append("partial ").Append(Keyword(type)).Append(' ').AppendLine(type.Name);
        sb.Append(indent).AppendLine("{");
        sb.Append(indent).AppendLine("    /// <summary>Decodes the root mapping of <paramref name=\"value\"/>.</summary>");
        sb.Append(indent).Append("    public static ").Append(self)
            .AppendLine(" FromStructuredValue(global::WasmGameQueue.Protocol.StructuredValue value) =>");
        sb.Append(indent).AppendLine("        FromStructuredValue(value.Reader());");
        sb.AppendLine();
        sb.Append(indent).AppendLine("    /// <summary>Decodes the mapping node bound to <paramref name=\"reader\"/>.</summary>");
        sb.Append(indent).Append("    public static ").Append(self)
            .AppendLine(" FromStructuredValue(global::WasmGameQueue.Protocol.StructuredValueReader reader) =>");
        sb.Append(indent).Append("        new ").Append(self).AppendLine("(");
        for (int i = 0; i < args.Count; i++)
        {
            sb.Append(indent).Append("            ").Append(args[i]).AppendLine(i < args.Count - 1 ? "," : ");");
        }
        sb.Append(indent).AppendLine("}");

        foreach (INamedTypeSymbol _ in containers)
        {
            indent = indent.Substring(4);
            sb.Append(indent).AppendLine("}");
        }

        return sb.ToString();
    }

    private static string Keyword(INamedTypeSymbol type) => (type.IsRecord, type.TypeKind) switch
    {
        (true, TypeKind.Struct) => "record struct",
        (true, _) => "record",
        (false, TypeKind.Struct) => "struct",
        _ => "class",
    };

    private static string ToSnakeCase(string name)
    {
        var sb = new StringBuilder(name.Length + 8);
        for (int i = 0; i < name.Length; i++)
        {
            char c = name[i];
            if (char.IsUpper(c))
            {
                bool boundary = i > 0 &&
                    (char.IsLower(name[i - 1]) || char.IsDigit(name[i - 1]) ||
                     (i + 1 < name.Length && char.IsLower(name[i + 1]) && char.IsUpper(name[i - 1])));
                if (boundary)
                {
                    sb.Append('_');
                }
                sb.Append(char.ToLowerInvariant(c));
            }
            else
            {
                sb.Append(c);
            }
        }
        return sb.ToString();
    }
}
