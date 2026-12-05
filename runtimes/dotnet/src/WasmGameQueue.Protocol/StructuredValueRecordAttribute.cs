namespace WasmGameQueue.Protocol;

/// <summary>
/// Marks a <c>partial</c> record, class, or struct as a view over a <see cref="StructuredValue"/> mapping.
/// The <c>WasmGameQueue.Protocol.Generators</c> source generator emits
/// <c>static T FromStructuredValue(StructuredValue)</c> and <c>static T FromStructuredValue(StructuredValueReader)</c>
/// that read each constructor parameter from the field named after it in <c>snake_case</c>, plus
/// <c>ToValueTree()</c> and <c>ToStructuredValue()</c> that write them back when each parameter has a
/// matching public property.
/// </summary>
/// <remarks>
/// Supported parameter types: <c>bool</c>, <c>int</c>, <c>long</c>, <c>uint</c>, <c>ulong</c>, <c>double</c>,
/// <c>string</c> (missing reads as empty), <c>string?</c> (missing reads as null), other
/// <see cref="StructuredValueRecordAttribute"/> types, and <c>IReadOnlyList&lt;T&gt;</c> of those types.
/// </remarks>
[AttributeUsage(AttributeTargets.Class | AttributeTargets.Struct, Inherited = false)]
public sealed class StructuredValueRecordAttribute : Attribute;

/// <summary>Overrides the mapping key read for a constructor parameter of a <see cref="StructuredValueRecordAttribute"/> type.</summary>
[AttributeUsage(AttributeTargets.Parameter | AttributeTargets.Property, Inherited = false)]
public sealed class StructuredFieldAttribute(string key) : Attribute
{
    public string Key { get; } = key;
}
