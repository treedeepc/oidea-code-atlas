package cn.treedeep.demo;

/** 订单数据：用于验证 record 组件、泛型及源码位置。 */
public record Order(String id, int amount, OrderStatus status) {
    public Order withStatus(OrderStatus next) {
        return new Order(id, amount, next);
    }
}
